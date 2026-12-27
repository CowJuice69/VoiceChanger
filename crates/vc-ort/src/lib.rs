//! Thin ONNX Runtime (`ort`) wrapper with DirectML GPU acceleration and
//! automatic fallback to the CPU execution provider.
//!
//! Phase 4 groundwork for the RVC pipeline: the neural models of the RVC
//! pipeline (content encoder, pitch extractor, generator) will run through this
//! crate on DirectML. For now it exposes the fixed-frame `[1, N] -> [1, N]`
//! f32 interface used by `vc-neural`, plus automatic DirectML -> CPU fallback.

use std::fmt;
use std::path::Path;
use std::sync::OnceLock;

use ort::environment::Environment;
use ort::ep::DirectML;
use ort::session::{Session, SessionInputValue};
use ort::value::Tensor;

/// ONNX Runtime only allows a single environment per process, so it is created
/// lazily once and shared by every session.
static ENVIRONMENT: OnceLock<Result<Environment, String>> = OnceLock::new();

fn environment() -> Result<&'static Environment, OrtError> {
    let slot = ENVIRONMENT.get_or_init(|| {
        ort::init()
            .with_name("VoiceChanger")
            .build()
            .map_err(|err| format!("falha ao inicializar o ONNX Runtime: {err}"))
    });
    slot.as_ref()
        .map_err(|message| OrtError::new(message.clone()))
}

/// Error raised by the ONNX Runtime backend.
#[derive(Debug, Clone)]
pub struct OrtError(pub String);

impl OrtError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for OrtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OrtError {}

fn ort_error(context: &str, err: impl fmt::Display) -> OrtError {
    OrtError(format!("{context}: {err}"))
}

/// Execution backend preference for ONNX Runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// Try DirectML (GPU) first and fall back to ONNX Runtime CPU.
    Auto,
    /// DirectML execution provider only (fails if no GPU/EP is available).
    DirectMl,
    /// ONNX Runtime CPU execution provider only.
    Cpu,
}

/// Fixed-frame `[1, N] -> [1, N]` f32 model running on ONNX Runtime.
pub struct OrtModel {
    session: Session,
    backend: &'static str,
    frame_len: usize,
}

impl OrtModel {
    /// Loads a model file with the requested backend preference and validates
    /// the fixed frame interface with a silent probe frame.
    pub fn load_file(path: &Path, backend: Backend, frame_len: usize) -> Result<Self, OrtError> {
        let bytes = std::fs::read(path).map_err(|err| {
            OrtError::new(format!("não foi possível ler {}: {err}", path.display()))
        })?;
        Self::load_bytes(&bytes, backend, frame_len)
    }

    /// Loads a model from memory with the requested backend preference.
    pub fn load_bytes(model: &[u8], backend: Backend, frame_len: usize) -> Result<Self, OrtError> {
        match backend {
            Backend::DirectMl => Self::load_with(model, true, frame_len),
            Backend::Cpu => Self::load_with(model, false, frame_len),
            Backend::Auto => match Self::load_with(model, true, frame_len) {
                Ok(model) => Ok(model),
                Err(directml_err) => Self::load_with(model, false, frame_len).map_err(|cpu_err| {
                    OrtError::new(format!(
                        "DirectML falhou ({directml_err}); fallback para ONNX Runtime CPU também falhou ({cpu_err})"
                    ))
                }),
            },
        }
    }

    fn load_with(model: &[u8], directml: bool, frame_len: usize) -> Result<Self, OrtError> {
        if frame_len == 0 {
            return Err(OrtError::new("frame_len não pode ser zero"));
        }
        let environment = environment()?;
        let mut builder = Session::builder(environment)
            .map_err(|err| ort_error("falha ao criar a sessão do ONNX Runtime", err))?;
        if directml {
            builder = builder
                .with_execution_providers([DirectML::default().build()])
                .map_err(|err| ort_error("DirectML indisponível", err))?;
        }
        let session = builder
            .commit_from_memory(model)
            .map_err(|err| ort_error("falha ao carregar o modelo ONNX", err))?;

        let mut loaded = Self {
            session,
            backend: if directml {
                "DirectML (GPU)"
            } else {
                "ONNX Runtime (CPU)"
            },
            frame_len,
        };
        // Probe with a silent frame to validate the [1, N] -> [1, N] interface.
        let mut probe = vec![0.0_f32; frame_len];
        loaded.run_frame(&mut probe)?;
        Ok(loaded)
    }

    /// Backend actually in use: `"DirectML (GPU)"` or `"ONNX Runtime (CPU)"`.
    pub fn backend_name(&self) -> &'static str {
        self.backend
    }

    pub fn frame_len(&self) -> usize {
        self.frame_len
    }

    /// Runs one frame in place: `frame` (length `frame_len`) is replaced by the
    /// model output. Fails if the output shape/type does not match.
    pub fn run_frame(&mut self, frame: &mut [f32]) -> Result<(), OrtError> {
        let n = self.frame_len;
        if frame.len() != n {
            return Err(OrtError::new(format!(
                "quadro com {} amostras; esperado {n}",
                frame.len()
            )));
        }
        let input = Tensor::from_array(([1_usize, n], frame.to_vec().into_boxed_slice()))
            .map_err(|err| ort_error("falha ao montar o tensor de entrada", err))?;
        let outputs = self
            .session
            .run(ort::inputs![input])
            .map_err(|err| ort_error("erro de inferência no ONNX Runtime", err))?;
        let (_shape, data) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|err| ort_error("falha ao ler a saída do modelo", err))?;
        if data.len() != n {
            return Err(OrtError::new(format!(
                "o modelo retornou {} amostras; esperado {n} (quadro fixo [1, {n}])",
                data.len()
            )));
        }
        frame.copy_from_slice(data);
        Ok(())
    }
}

/// Input tensor for generic multi-input sessions.
#[derive(Clone, Debug)]
pub enum OrtInput {
    /// f32 tensor with the given shape (row-major data).
    F32 { shape: Vec<usize>, data: Vec<f32> },
    /// i64 tensor with the given shape (row-major data).
    I64 { shape: Vec<usize>, data: Vec<i64> },
}

impl OrtInput {
    pub fn f32(shape: &[usize], data: Vec<f32>) -> Self {
        OrtInput::F32 {
            shape: shape.to_vec(),
            data,
        }
    }

    pub fn i64(shape: &[usize], data: Vec<i64>) -> Self {
        OrtInput::I64 {
            shape: shape.to_vec(),
            data,
        }
    }
}

/// Output tensor extracted from a session run (f32 tensors only).
#[derive(Clone, Debug)]
pub struct OrtOutput {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
}

/// Generic multi-input/multi-output ONNX Runtime session (f32/i64 inputs,
/// f32 outputs). Used by the RVC pipeline (content encoder, pitch extractor
/// and multi-input generator).
pub struct OrtSession {
    session: Session,
    backend: &'static str,
}

impl OrtSession {
    /// Loads a model file with the requested backend preference (DirectML with
    /// automatic fallback to ONNX Runtime CPU for [`Backend::Auto`]).
    pub fn load_file(path: &Path, backend: Backend) -> Result<Self, OrtError> {
        match backend {
            Backend::DirectMl => Self::load_with(path, true),
            Backend::Cpu => Self::load_with(path, false),
            Backend::Auto => match Self::load_with(path, true) {
                Ok(session) => Ok(session),
                Err(directml_err) => Self::load_with(path, false).map_err(|cpu_err| {
                    OrtError::new(format!(
                        "DirectML falhou ({directml_err}); fallback para ONNX Runtime CPU também falhou ({cpu_err})"
                    ))
                }),
            },
        }
    }

    fn load_with(path: &Path, directml: bool) -> Result<Self, OrtError> {
        let environment = environment()?;
        let mut builder = Session::builder(environment)
            .map_err(|err| ort_error("falha ao criar a sessão do ONNX Runtime", err))?;
        if directml {
            builder = builder
                .with_execution_providers([DirectML::default().build()])
                .map_err(|err| ort_error("DirectML indisponível", err))?;
        }
        let session = builder.commit_from_file(path).map_err(|err| {
            ort_error(
                &format!("falha ao carregar o modelo ONNX {}", path.display()),
                err,
            )
        })?;
        Ok(Self {
            session,
            backend: if directml {
                "DirectML (GPU)"
            } else {
                "ONNX Runtime (CPU)"
            },
        })
    }

    pub fn backend_name(&self) -> &'static str {
        self.backend
    }

    /// Runs the session with named inputs and returns all outputs (f32).
    pub fn run(&mut self, inputs: &[(&str, OrtInput)]) -> Result<Vec<OrtOutput>, OrtError> {
        let mut feed: Vec<(String, SessionInputValue)> = Vec::with_capacity(inputs.len());
        for (name, input) in inputs {
            let value: SessionInputValue = match input {
                OrtInput::F32 { shape, data } => {
                    let tensor = Tensor::from_array((shape.clone(), data.clone()))
                        .map_err(|err| ort_error("falha ao montar tensor f32", err))?;
                    tensor.into()
                }
                OrtInput::I64 { shape, data } => {
                    let tensor = Tensor::from_array((shape.clone(), data.clone()))
                        .map_err(|err| ort_error("falha ao montar tensor i64", err))?;
                    tensor.into()
                }
            };
            feed.push(((*name).to_string(), value));
        }
        let outputs = self
            .session
            .run(feed)
            .map_err(|err| ort_error("erro de inferência no ONNX Runtime", err))?;
        let mut result = Vec::with_capacity(outputs.len());
        for (_, output) in outputs.iter() {
            let (shape, data) = output
                .try_extract_tensor::<f32>()
                .map_err(|err| ort_error("saída do modelo não é um tensor f32", err))?;
            result.push(OrtOutput {
                shape: shape.iter().map(|&d| d.max(0) as usize).collect(),
                data: data.to_vec(),
            });
        }
        Ok(result)
    }
}
