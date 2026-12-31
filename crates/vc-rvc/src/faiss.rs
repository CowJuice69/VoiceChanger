//! Minimal FAISS index reader for RVC retrieval (`*.index`).
//!
//! RVC training stores ContentVec features of the target speaker in a FAISS
//! index (`faiss.index_factory(768, "IVF<nlist>,Flat")` with L2 metric, usually
//! saved as `added_IVF…_Flat_nprobe_1_<voice>.index`). At inference, each
//! ContentVec frame queries its 8 nearest neighbours, which are averaged with
//! weights `1 / distance²` and blended with the original frame at `index_rate`
//! (see [`FaissIndex::blend`], matching the official RVC `pipeline.py`).
//!
//! The crate has no FAISS/C++ dependency: this module parses the small subset
//! of the FAISS binary format RVC uses — `IndexIVFFlat` (`IwFl`, plus the
//! legacy `IvFl`/`IvFL` layout) and a flat `IndexFlatL2` quantizer (`IxF2`) —
//! and performs the search in Rust. Unsupported index types return an error
//! (and the pipeline then simply runs without retrieval).

use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};

use crate::pipeline::RvcManifest;

/// Default retrieval blend (`index_rate` in RVC WebUI): `0.75`.
pub const DEFAULT_INDEX_RATE: f32 = 0.75;
/// Default unvoiced-frame protection (`protect` in RVC): `0.5` = off, the same
/// default as VCClient (the realtime RVC pipeline has no protect).
pub const DEFAULT_PROTECT: f32 = 0.5;
/// Number of nearest neighbours averaged per frame (official RVC uses `k=8`).
pub const RETRIEVAL_K: usize = 8;

/// Weight of the index-mixed feature on a frame for the official RVC
/// `protect` setting (offline `infer/vc/pipeline.py`): on **unvoiced** frames
/// (raw RMVPE f0 = 0, e.g. s/t/f consonants and breaths) a value below `0.5`
/// blends the result toward the original ContentVec feature,
/// `phone = protect * mixed + (1 - protect) * original`; voiced frames and
/// `protect >= 0.5` (off) use the full mixed feature (`1.0`). Non-finite
/// values count as `0.5` (off); values are clamped to `0..=0.5`.
pub fn protect_weight(protect: f32, unvoiced: bool) -> f32 {
    let p = if protect.is_finite() {
        protect.clamp(0.0, 0.5)
    } else {
        DEFAULT_PROTECT
    };
    if unvoiced && p < 0.5 { p } else { 1.0 }
}
/// Upper bound for the ContentVec dimension we accept from an index file.
const MAX_DIM: i32 = 4096;

/// Loaded FAISS index with the stored vectors arranged by FAISS id
/// (`vectors[id * dim .. (id + 1) * dim]`, i.e. `index.reconstruct_n`).
#[derive(Clone, Debug)]
pub struct FaissIndex {
    dim: usize,
    ntotal: usize,
    nprobe: usize,
    vectors: Vec<f32>,
    norms: Vec<f32>,
    /// Inverted lists for IVF indexes (`None` for `IndexFlatL2`).
    centroids: Vec<f32>,
    centroid_norms: Vec<f32>,
    /// Vector ids stored in each inverted list.
    lists: Vec<Vec<u32>>,
}

impl FaissIndex {
    /// Loads a FAISS index file (`IndexIVFFlat` L2 or `IndexFlatL2`).
    pub fn load(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|err| format!("could not open {}: {err}", path.display()))?;
        let len = file
            .metadata()
            .map_err(|err| format!("could not read {}: {err}", path.display()))?
            .len();
        let mut reader = FaissReader::new(BufReader::with_capacity(256 * 1024, file), len);
        let tag = reader.fourcc()?;
        match &tag {
            b"IxF2" => load_flat(&mut reader),
            b"IwFl" => load_ivf_modern(&mut reader),
            b"IvFl" | b"IvFL" => load_ivf_legacy(&mut reader, &tag),
            other => Err(format!(
                "unsupported FAISS index type '{}' (only IndexIVFFlat L2 and IndexFlatL2 are supported)",
                String::from_utf8_lossy(other)
            )),
        }
    }

    /// Feature dimension (`768` for RVC / ContentVec).
    pub fn dim(&self) -> usize {
        self.dim
    }

    /// Number of stored vectors (`index.ntotal`).
    pub fn ntotal(&self) -> usize {
        self.ntotal
    }

    /// Number of inverted lists probed per query (`index.nprobe`; `1` for RVC indexes).
    pub fn nprobe(&self) -> usize {
        self.nprobe
    }

    /// True when this is an IVF index with inverted lists.
    pub fn is_ivf(&self) -> bool {
        !self.centroids.is_empty()
    }

    /// Returns the `k` nearest stored vectors for `query` as `(squared L2 distance, id)`,
    /// sorted by ascending distance. Mirrors `faiss.Index.search(query, k)`.
    pub fn search(&self, query: &[f32], k: usize) -> Vec<(f32, i64)> {
        if k == 0 || self.dim == 0 || query.len() != self.dim || self.ntotal == 0 {
            return Vec::new();
        }
        let qnorm = squared_norm(query);
        let mut candidates: Vec<(f32, u32)> = Vec::new();
        if self.centroids.is_empty() {
            if let Some(list) = self.lists.first() {
                self.collect_distances(query, qnorm, list, &mut candidates);
            }
        } else {
            let nlist = self.centroids.len() / self.dim;
            let mut centroid_distances: Vec<(f32, usize)> = (0..nlist)
                .map(|list| {
                    let centroid = &self.centroids[list * self.dim..(list + 1) * self.dim];
                    let distance =
                        (qnorm + self.centroid_norms[list] - 2.0 * dot(query, centroid)).max(0.0);
                    (distance, list)
                })
                .collect();
            let probes = self.nprobe.clamp(1, nlist);
            if probes < centroid_distances.len() {
                centroid_distances
                    .select_nth_unstable_by(probes - 1, |a, b| a.0.total_cmp(&b.0));
                centroid_distances.truncate(probes);
            }
            for (_, list) in centroid_distances {
                if let Some(ids) = self.lists.get(list) {
                    self.collect_distances(query, qnorm, ids, &mut candidates);
                }
            }
        }
        if candidates.len() > k {
            candidates.select_nth_unstable_by(k - 1, |a, b| a.0.total_cmp(&b.0));
            candidates.truncate(k);
        }
        candidates.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        candidates
            .into_iter()
            .map(|(distance, id)| (distance, i64::from(id)))
            .collect()
    }

    /// Applies RVC index retrieval to `frames × dim` ContentVec features:
    /// for every frame, the `k=8` nearest stored vectors are averaged with
    /// weights `1 / distance²`, then blended with the original frame:
    /// `frame = index_rate * retrieved + (1 - index_rate) * frame`.
    ///
    /// `index_rate <= 0` leaves the features untouched.
    pub fn blend(&self, feats: &mut [f32], frames: usize, index_rate: f32) -> Result<(), String> {
        let expected = frames
            .checked_mul(self.dim)
            .ok_or_else(|| "feature buffer size overflow".to_string())?;
        if feats.len() != expected || (self.dim != 0 && self.vectors.len() < self.ntotal * self.dim) {
            return Err(format!(
                "index blend shape mismatch: {} features, expected {frames} × {}",
                feats.len(),
                self.dim
            ));
        }
        let rate = if index_rate.is_finite() {
            index_rate.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if rate <= 0.0 || frames == 0 || self.ntotal == 0 || self.dim == 0 {
            return Ok(());
        }
        let mut retrieved = vec![0.0_f64; self.dim];
        for frame in 0..frames {
            let row_start = frame * self.dim;
            let neighbors = {
                let row = &feats[row_start..row_start + self.dim];
                self.search(row, RETRIEVAL_K)
            };
            if neighbors.is_empty() {
                continue;
            }
            retrieved.fill(0.0);
            let mut weight_sum = 0.0_f64;
            for &(score, id) in &neighbors {
                let distance = f64::from(score.max(0.0));
                // Official RVC: weight = (1 / score)^2, normalized over the k neighbours.
                // A clamped denominator avoids inf/NaN for exact matches (score 0).
                let weight = 1.0 / (distance * distance).max(1e-24);
                weight_sum += weight;
                let vector_start = id as usize * self.dim;
                let vector = &self.vectors[vector_start..vector_start + self.dim];
                for (acc, &value) in retrieved.iter_mut().zip(vector.iter()) {
                    *acc += weight * f64::from(value);
                }
            }
            if weight_sum > 0.0 {
                let inv = 1.0 / weight_sum;
                let r = f64::from(rate);
                for j in 0..self.dim {
                    let original = f64::from(feats[row_start + j]);
                    let mixed = r * (retrieved[j] * inv) + (1.0 - r) * original;
                    feats[row_start + j] = mixed as f32;
                }
            }
        }
        Ok(())
    }

    fn collect_distances(
        &self,
        query: &[f32],
        qnorm: f32,
        ids: &[u32],
        out: &mut Vec<(f32, u32)>,
    ) {
        out.reserve(ids.len());
        for &id in ids {
            let start = id as usize * self.dim;
            let vector = &self.vectors[start..start + self.dim];
            let distance = (qnorm + self.norms[id as usize] - 2.0 * dot(query, vector)).max(0.0);
            out.push((distance, id));
        }
    }
}

/// Finds the FAISS retrieval index for a voice pack: `manifest.index_file`
/// when set, otherwise a `*.index` file in `model_dir` (`added_*` preferred).
pub fn resolve_index_path(model_dir: &Path, manifest: &RvcManifest) -> Option<PathBuf> {
    if let Some(name) = manifest.index_file.as_deref() {
        return Some(model_dir.join(name));
    }
    find_index_in_dir(model_dir)
}

/// Picks a `*.index` file in `dir` (`added_*` preferred, then lexicographic).
pub fn find_index_in_dir(dir: &Path) -> Option<PathBuf> {
    let mut indexes: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("index"))
        })
        .collect();
    indexes.sort();
    indexes
        .iter()
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.to_ascii_lowercase().starts_with("added_"))
        })
        .cloned()
        .or_else(|| indexes.into_iter().next())
}

// ---------------------------------------------------------------------------
// FAISS one-pass sequential reader
// ---------------------------------------------------------------------------

struct FaissReader<R: Read> {
    inner: R,
    remaining: u64,
}

impl<R: Read> FaissReader<R> {
    fn new(inner: R, len: u64) -> Self {
        Self {
            inner,
            remaining: len,
        }
    }

    fn ensure(&self, bytes: u64) -> Result<(), String> {
        if bytes > self.remaining {
            return Err("unexpected end of FAISS index file".to_string());
        }
        Ok(())
    }

    fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), String> {
        self.ensure(buf.len() as u64)?;
        self.inner
            .read_exact(buf)
            .map_err(|err| format!("could not read FAISS index: {err}"))?;
        self.remaining -= buf.len() as u64;
        Ok(())
    }

    fn fourcc(&mut self) -> Result<[u8; 4], String> {
        let mut tag = [0u8; 4];
        self.read_exact(&mut tag)?;
        Ok(tag)
    }

    fn u8(&mut self) -> Result<u8, String> {
        let mut buf = [0u8; 1];
        self.read_exact(&mut buf)?;
        Ok(buf[0])
    }

    fn u32(&mut self) -> Result<u32, String> {
        let mut buf = [0u8; 4];
        self.read_exact(&mut buf)?;
        Ok(u32::from_le_bytes(buf))
    }

    fn i32(&mut self) -> Result<i32, String> {
        let mut buf = [0u8; 4];
        self.read_exact(&mut buf)?;
        Ok(i32::from_le_bytes(buf))
    }

    fn u64(&mut self) -> Result<u64, String> {
        let mut buf = [0u8; 8];
        self.read_exact(&mut buf)?;
        Ok(u64::from_le_bytes(buf))
    }

    fn i64(&mut self) -> Result<i64, String> {
        let mut buf = [0u8; 8];
        self.read_exact(&mut buf)?;
        Ok(i64::from_le_bytes(buf))
    }

    /// Skips `bytes` (verifying that the file actually contains them).
    fn skip(&mut self, bytes: u64) -> Result<(), String> {
        self.ensure(bytes)?;
        let copied = io::copy(
            &mut self.inner.by_ref().take(bytes),
            &mut io::sink(),
        )
        .map_err(|err| format!("could not read FAISS index: {err}"))?;
        if copied != bytes {
            return Err("unexpected end of FAISS index file".to_string());
        }
        self.remaining -= bytes;
        Ok(())
    }

    /// Reads `count` little-endian `f32` values, appending them to `out`.
    fn read_f32_into(&mut self, out: &mut Vec<f32>, count: usize) -> Result<(), String> {
        let bytes = (count as u64)
            .checked_mul(4)
            .ok_or_else(|| "FAISS vector size overflow".to_string())?;
        self.ensure(bytes)?;
        out.reserve(count);
        // 16 KiB of floats per chunk (4-byte aligned).
        let mut buf = [0u8; 16 * 1024];
        let mut left = count;
        while left > 0 {
            let n = left.min(buf.len() / 4);
            self.read_exact(&mut buf[..n * 4])?;
            for pair in buf[..n * 4].as_chunks::<4>().0 {
                out.push(f32::from_le_bytes(*pair));
            }
            left -= n;
        }
        Ok(())
    }

    /// Reads `count` little-endian `i64` ids.
    fn read_ids(&mut self, count: usize) -> Result<Vec<i64>, String> {
        let bytes = (count as u64)
            .checked_mul(8)
            .ok_or_else(|| "FAISS id count overflow".to_string())?;
        self.ensure(bytes)?;
        let mut ids = Vec::with_capacity(count);
        let mut buf = [0u8; 16 * 1024];
        let mut left = count;
        while left > 0 {
            let n = left.min(buf.len() / 8);
            self.read_exact(&mut buf[..n * 8])?;
            for chunk in buf[..n * 8].as_chunks::<8>().0 {
                ids.push(i64::from_le_bytes(*chunk));
            }
            left -= n;
        }
        Ok(ids)
    }
}

struct IndexHeader {
    dim: usize,
    ntotal: usize,
    metric: i32,
}

/// Reads the common FAISS `Index` header (`d`, `ntotal`, dummies, trained, metric).
fn read_index_header<R: Read>(reader: &mut FaissReader<R>) -> Result<IndexHeader, String> {
    let dim = reader.i32()?;
    if !(1..=MAX_DIM).contains(&dim) {
        return Err(format!("invalid FAISS dimension {dim}"));
    }
    let ntotal = reader.i64()?;
    if ntotal < 0 {
        return Err(format!("invalid FAISS ntotal {ntotal}"));
    }
    let _dummy1 = reader.i64()?;
    let _dummy2 = reader.i64()?;
    let is_trained = reader.u8()?;
    if is_trained == 0 {
        return Err("FAISS index is not trained".to_string());
    }
    if is_trained != 1 {
        return Err(format!("invalid FAISS bool value {is_trained}"));
    }
    let metric = reader.i32()?;
    if metric > 1 {
        // MetricType > INNER_PRODUCT carries a float metric_arg.
        let _metric_arg = reader.u32()?;
    }
    Ok(IndexHeader {
        dim: dim as usize,
        ntotal: ntotal as usize,
        metric,
    })
}

fn require_l2(metric: i32, what: &str) -> Result<(), String> {
    if metric != 1 {
        return Err(format!(
            "unsupported FAISS metric {metric} in {what} (only L2 is supported)"
        ));
    }
    Ok(())
}

/// Reads the `xb` vector of an `IndexFlat` (L2) quantizer/flat index.
fn read_flat_l2<R: Read>(reader: &mut FaissReader<R>, tag: [u8; 4]) -> Result<(IndexHeader, Vec<f32>), String> {
    if &tag != b"IxF2" {
        return Err(format!(
            "unsupported FAISS quantizer/flat type '{}' (only IndexFlatL2 is supported)",
            String::from_utf8_lossy(&tag)
        ));
    }
    let header = read_index_header(reader)?;
    require_l2(header.metric, "IndexFlatL2")?;
    let count = header
        .ntotal
        .checked_mul(header.dim)
        .ok_or_else(|| "FAISS ntotal × d overflow".to_string())?;
    // Older FAISS wrote `floats / 4` in this length field, newer versions write
    // the float count; the payload is always `ntotal × d` floats.
    let stored = reader.u64()?;
    let valid = stored == count as u64
        || stored
            .checked_mul(4)
            .is_some_and(|times_four| times_four == count as u64);
    if !valid {
        return Err(format!(
            "invalid FAISS flat vector length {stored} (expected {count} floats)"
        ));
    }
    let mut data = Vec::new();
    reader.read_f32_into(&mut data, count)?;
    Ok((header, data))
}

fn load_flat<R: Read>(reader: &mut FaissReader<R>) -> Result<FaissIndex, String> {
    // The tag was already consumed by `load`.
    let header = read_index_header(reader)?;
    require_l2(header.metric, "IndexFlatL2")?;
    let count = header
        .ntotal
        .checked_mul(header.dim)
        .ok_or_else(|| "FAISS ntotal × d overflow".to_string())?;
    let stored = reader.u64()?;
    let valid = stored == count as u64
        || stored
            .checked_mul(4)
            .is_some_and(|times_four| times_four == count as u64);
    if !valid {
        return Err(format!(
            "invalid FAISS flat vector length {stored} (expected {count} floats)"
        ));
    }
    let mut vectors = Vec::new();
    reader.read_f32_into(&mut vectors, count)?;
    let norms = vector_norms(&vectors, header.dim, header.ntotal);
    let lists = if header.ntotal == 0 {
        Vec::new()
    } else {
        vec![(0..header.ntotal as u32).collect()]
    };
    Ok(FaissIndex {
        dim: header.dim,
        ntotal: header.ntotal,
        nprobe: 1,
        vectors,
        norms,
        centroids: Vec::new(),
        centroid_norms: Vec::new(),
        lists,
    })
}

struct IvfHeader {
    dim: usize,
    ntotal: usize,
    nlist: usize,
    nprobe: usize,
    centroids: Vec<f32>,
    centroid_norms: Vec<f32>,
}

/// Reads the IVF header shared by modern and legacy `IndexIVFFlat` files:
/// `Index` header, `nlist`, `nprobe` and the L2 quantizer.
fn read_ivf_header<R: Read>(reader: &mut FaissReader<R>) -> Result<IvfHeader, String> {
    let header = read_index_header(reader)?;
    require_l2(header.metric, "IndexIVFFlat")?;
    let nlist = reader.u64()?;
    let nprobe = reader.u64()?;
    if nlist == 0 || nlist > 10_000_000 {
        return Err(format!("invalid FAISS nlist {nlist}"));
    }
    if nprobe == 0 {
        return Err("invalid FAISS nprobe 0".to_string());
    }
    let nlist = nlist as usize;
    let quantizer_tag = reader.fourcc()?;
    let (quantizer, centroids) = read_flat_l2(reader, quantizer_tag)?;
    if quantizer.dim != header.dim {
        return Err(format!(
            "FAISS quantizer dimension {} does not match index dimension {}",
            quantizer.dim, header.dim
        ));
    }
    if quantizer.ntotal != nlist {
        return Err(format!(
            "FAISS quantizer has {} vectors but nlist is {nlist}",
            quantizer.ntotal
        ));
    }
    let centroid_norms = vector_norms(&centroids, header.dim, nlist);
    Ok(IvfHeader {
        dim: header.dim,
        ntotal: header.ntotal,
        nlist,
        nprobe: nprobe.min(nlist as u64) as usize,
        centroids,
        centroid_norms,
    })
}

/// Reads `DirectMap`: type byte, `array` vector (`idx_t` = i64) and, for
/// `Hashtable` (type 2), a vector of `(idx_t, idx_t)` pairs. The pipeline does
/// not need the map itself, only to skip it.
fn read_direct_map<R: Read>(reader: &mut FaissReader<R>) -> Result<(), String> {
    let kind = reader.u8()?;
    if kind > 2 {
        return Err(format!("invalid FAISS direct map type {kind}"));
    }
    let array_len = reader.u64()?;
    reader.skip(
        array_len
            .checked_mul(8)
            .ok_or_else(|| "FAISS direct map overflow".to_string())?,
    )?;
    if kind == 2 {
        let pairs = reader.u64()?;
        reader.skip(
            pairs
                .checked_mul(16)
                .ok_or_else(|| "FAISS direct map overflow".to_string())?,
        )?;
    }
    Ok(())
}

/// Reads `ArrayInvertedLists` (`ilar`) sizes and per-list codes + ids, placing
/// every vector at its FAISS id.
type IndexedLists = (Vec<f32>, Vec<f32>, Vec<Vec<u32>>);

#[allow(clippy::too_many_arguments)]
fn read_inverted_lists<R: Read>(
    reader: &mut FaissReader<R>,
    header: &IvfHeader,
    list_sizes: &[usize],
    ids_in_header: Option<&[Vec<i64>]>,
) -> Result<IndexedLists, String> {
    let dim = header.dim;
    let total_floats = header
        .ntotal
        .checked_mul(dim)
        .ok_or_else(|| "FAISS vector count overflow".to_string())?;
    // The codes alone must fit in the unread part of the file before allocating.
    reader.ensure((total_floats as u64) * 4)?;
    let mut vectors = vec![0.0_f32; total_floats];
    let mut norms = vec![0.0_f32; header.ntotal];
    let mut seen = vec![false; header.ntotal];
    let mut lists: Vec<Vec<u32>> = vec![Vec::new(); header.nlist];
    let mut codes = Vec::new();
    let mut ids = Vec::new();
    for (list_index, &list_len) in list_sizes.iter().enumerate() {
        codes.clear();
        reader.read_f32_into(&mut codes, list_len * dim)?;
        if let Some(preloaded) = ids_in_header {
            let Some(preloaded_ids) = preloaded.get(list_index) else {
                return Err("missing legacy FAISS ids".to_string());
            };
            if preloaded_ids.len() != list_len {
                return Err("legacy FAISS ids and codes lengths differ".to_string());
            }
            ids.clear();
            ids.extend_from_slice(preloaded_ids);
        } else {
            ids = reader.read_ids(list_len)?;
        }
        for (row, &id) in ids.iter().enumerate() {
            if id < 0 || id as usize >= header.ntotal || seen[id as usize] {
                return Err(format!("invalid or duplicate FAISS vector id {id}"));
            }
            let id = id as usize;
            seen[id] = true;
            let source = &codes[row * dim..(row + 1) * dim];
            let target = &mut vectors[id * dim..(id + 1) * dim];
            target.copy_from_slice(source);
            norms[id] = squared_norm(source);
            lists[list_index].push(id as u32);
        }
    }
    if seen.iter().any(|seen| !seen) {
        return Err("FAISS index is missing vectors (ids do not cover 0..ntotal)".to_string());
    }
    Ok((vectors, norms, lists))
}

fn load_ivf_modern<R: Read>(reader: &mut FaissReader<R>) -> Result<FaissIndex, String> {
    let header = read_ivf_header(reader)?;
    read_direct_map(reader)?;
    let invlists_tag = reader.fourcc()?;
    if &invlists_tag != b"ilar" {
        return Err(format!(
            "unsupported FAISS inverted list type '{}' (only ArrayInvertedLists 'ilar' is supported)",
            String::from_utf8_lossy(&invlists_tag)
        ));
    }
    let nlist_file = reader.u64()?;
    if nlist_file as usize != header.nlist {
        return Err(format!(
            "FAISS inverted list count {nlist_file} does not match nlist {}",
            header.nlist
        ));
    }
    let code_size = reader.u64()?;
    let expected_code_size = (header.dim as u64) * 4;
    if code_size != expected_code_size {
        return Err(format!(
            "unsupported FAISS code size {code_size} (expected {expected_code_size} for Flat L2)"
        ));
    }
    let list_type = reader.fourcc()?;
    let mut list_sizes = vec![0usize; header.nlist];
    let mut total = 0u64;
    if &list_type == b"full" {
        let sizes_count = reader.u64()?;
        if sizes_count as usize != header.nlist {
            return Err(format!(
                "FAISS sizes count {sizes_count} does not match nlist {}",
                header.nlist
            ));
        }
        for slot in &mut list_sizes {
            let size = reader.u64()?;
            total = total
                .checked_add(size)
                .ok_or_else(|| "FAISS list size overflow".to_string())?;
            *slot = usize::try_from(size).map_err(|_| "FAISS list too large".to_string())?;
        }
    } else if &list_type == b"sprs" {
        // Sparse size table (written when some inverted lists are empty):
        // `std::vector<size_t>` with `(list_index, size)` pairs for the
        // non-empty lists (the vector count is the number of size_t entries).
        let entries = reader.u64()?;
        if entries % 2 != 0 {
            return Err(format!(
                "invalid FAISS sparse size table ({entries} entries, expected pairs)"
            ));
        }
        let pairs = entries / 2;
        if pairs as usize > header.nlist {
            return Err(format!(
                "FAISS sparse size table has {pairs} pairs for nlist {}",
                header.nlist
            ));
        }
        for _ in 0..pairs {
            let list_index = reader.u64()? as usize;
            let size = reader.u64()?;
            if list_index >= header.nlist {
                return Err(format!(
                    "FAISS sparse list index {list_index} out of range (nlist {})",
                    header.nlist
                ));
            }
            if list_sizes[list_index] != 0 {
                return Err(format!("duplicate FAISS sparse list index {list_index}"));
            }
            total = total
                .checked_add(size)
                .ok_or_else(|| "FAISS list size overflow".to_string())?;
            list_sizes[list_index] =
                usize::try_from(size).map_err(|_| "FAISS list too large".to_string())?;
        }
    } else {
        return Err(format!(
            "unsupported FAISS list type '{}' (only 'full' and 'sprs' are supported)",
            String::from_utf8_lossy(&list_type)
        ));
    }
    if total as usize != header.ntotal {
        return Err(format!(
            "FAISS inverted lists hold {total} vectors but ntotal is {}",
            header.ntotal
        ));
    }
    let (vectors, norms, lists) = read_inverted_lists(reader, &header, &list_sizes, None)?;
    Ok(FaissIndex {
        dim: header.dim,
        ntotal: header.ntotal,
        nprobe: header.nprobe,
        vectors,
        norms,
        centroids: header.centroids,
        centroid_norms: header.centroid_norms,
        lists,
    })
}

fn load_ivf_legacy<R: Read>(reader: &mut FaissReader<R>, tag: &[u8; 4]) -> Result<FaissIndex, String> {
    let header = read_ivf_header(reader)?;
    // Legacy layout stores the id vectors right after the quantizer.
    let mut ids_by_list: Vec<Vec<i64>> = Vec::with_capacity(header.nlist);
    for _ in 0..header.nlist {
        let count = reader.u64()?;
        let count = usize::try_from(count).map_err(|_| "FAISS id vector too large".to_string())?;
        ids_by_list.push(reader.read_ids(count)?);
    }
    read_direct_map(reader)?;
    let list_sizes: Vec<usize> = ids_by_list.iter().map(Vec::len).collect();
    let total: usize = list_sizes.iter().sum();
    if total != header.ntotal {
        return Err(format!(
            "legacy FAISS inverted lists hold {total} vectors but ntotal is {}",
            header.ntotal
        ));
    }
    let dim = header.dim;
    if tag == b"IvFL" {
        // `std::vector<uint8_t>` codes: per-list byte count followed by raw f32 bytes.
        let mut vectors = vec![0.0_f32; header.ntotal * dim];
        let mut norms = vec![0.0_f32; header.ntotal];
        let mut seen = vec![false; header.ntotal];
        let mut lists: Vec<Vec<u32>> = vec![Vec::new(); header.nlist];
        let mut codes = Vec::new();
        for (list_index, &n) in list_sizes.iter().enumerate() {
            let byte_count = reader.u64()?;
            if byte_count as usize != n * dim * 4 {
                return Err("legacy FAISS codes size does not match ids".to_string());
            }
            codes.clear();
            reader.read_f32_into(&mut codes, n * dim)?;
            for (row, &raw_id) in ids_by_list[list_index].iter().enumerate() {
                if raw_id < 0 || raw_id as usize >= header.ntotal || seen[raw_id as usize] {
                    return Err(format!("invalid or duplicate FAISS vector id {raw_id}"));
                }
                let id = raw_id as usize;
                seen[id] = true;
                let source = &codes[row * dim..(row + 1) * dim];
                vectors[id * dim..(id + 1) * dim].copy_from_slice(source);
                norms[id] = squared_norm(source);
                lists[list_index].push(id as u32);
            }
        }
        if seen.iter().any(|seen| !seen) {
            return Err("FAISS index is missing vectors (ids do not cover 0..ntotal)".to_string());
        }
        return Ok(FaissIndex {
            dim,
            ntotal: header.ntotal,
            nprobe: header.nprobe,
            vectors,
            norms,
            centroids: header.centroids,
            centroid_norms: header.centroid_norms,
            lists,
        });
    }
    // `IvFl`: per-list `std::vector<float>` codes (a float count, then the values).
    let (vectors, norms, lists) =
        read_inverted_lists(reader, &header, &list_sizes, Some(&ids_by_list))?;
    Ok(FaissIndex {
        dim,
        ntotal: header.ntotal,
        nprobe: header.nprobe,
        vectors,
        norms,
        centroids: header.centroids,
        centroid_norms: header.centroid_norms,
        lists,
    })
}

fn squared_norm(values: &[f32]) -> f32 {
    dot(values, values)
}

fn vector_norms(vectors: &[f32], dim: usize, count: usize) -> Vec<f32> {
    let mut norms = Vec::with_capacity(count);
    for row in vectors[..count * dim].chunks_exact(dim) {
        norms.push(squared_norm(row));
    }
    norms
}

/// Dot product with 8 independent accumulators so LLVM keeps the loop fast
/// without reassociating floating point (no `fast-math` in Rust).
fn dot(a: &[f32], b: &[f32]) -> f32 {
    debug_assert_eq!(a.len(), b.len());
    let mut lanes = [0.0_f32; 8];
    let (a_chunks, a_remainder) = a.as_chunks::<8>();
    let (b_chunks, b_remainder) = b.as_chunks::<8>();
    for (x, y) in a_chunks.iter().zip(b_chunks.iter()) {
        lanes[0] += x[0] * y[0];
        lanes[1] += x[1] * y[1];
        lanes[2] += x[2] * y[2];
        lanes[3] += x[3] * y[3];
        lanes[4] += x[4] * y[4];
        lanes[5] += x[5] * y[5];
        lanes[6] += x[6] * y[6];
        lanes[7] += x[7] * y[7];
    }
    let mut sum = lanes.iter().sum::<f32>();
    for (&x, &y) in a_remainder.iter().zip(b_remainder.iter()) {
        sum += x * y;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::excessive_precision)]
    const QUERIES: [[f32; 8]; 3] = [
        [
            1.27698088,
            -1.00129139,
            1.68358624,
            -0.53097653,
            1.04487276,
            0.06798662,
            -0.41214937,
            -1.80769682,
        ],
        [
            -0.17156450,
            -1.55938327,
            0.96729922,
            1.51679265,
            -0.79691100,
            0.30197075,
            -0.72539151,
            -0.62848473,
        ],
        [
            0.77449471,
            -0.03853826,
            1.73964798,
            -0.48223248,
            0.99933636,
            0.09741341,
            0.79577804,
            -0.44715765,
        ],
    ];

    // Reference `faiss.IndexIVFFlat.search(query, k=8)` results (FAISS 1.16.1)
    // for `tests/fixtures/faiss_ivf_sample.index` (d=8, nlist=4, 50 vectors, nprobe=1).
    #[allow(clippy::type_complexity, clippy::excessive_precision)]
    const EXPECTED: [&[(f32, i64)]; 3] = [
        &[
            (7.15319, 16),
            (10.65891, 46),
            (12.00231, 20),
            (12.71938, 32),
            (13.16924, 15),
            (14.54464, 22),
            (14.89828, 38),
            (15.74172, 31),
        ],
        &[
            (6.43508, 45),
            (7.01191, 42),
            (7.17568, 30),
            (8.85161, 39),
            (9.73084, 12),
            (11.49663, 48),
            (11.86120, 25),
            (12.50703, 9),
        ],
        &[
            (8.96675, 24),
            (9.62591, 0),
            (10.21507, 43),
            (15.72737, 17),
            (18.28711, 37),
            (21.65614, 40),
            (29.86697, 13),
        ],
    ];

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join(name)
    }

    #[test]
    fn ivf_flat_index_matches_faiss_search() {
        let index = FaissIndex::load(&fixture("faiss_ivf_sample.index")).unwrap();
        assert_eq!(index.dim(), 8);
        assert_eq!(index.ntotal(), 50);
        assert_eq!(index.nprobe(), 1);
        assert!(index.is_ivf());
        for (query, expected) in QUERIES.iter().zip(EXPECTED.iter()) {
            let got = index.search(query, RETRIEVAL_K);
            assert_eq!(got.len(), expected.len(), "query {query:?}");
            for ((distance, id), &(exp_distance, exp_id)) in got.iter().zip(expected.iter()) {
                assert_eq!(*id, exp_id, "id mismatch (got {got:?})");
                assert!(
                    (distance - exp_distance).abs() < 1e-3,
                    "distance {distance} != {exp_distance} (got {got:?})"
                );
            }
        }
        // A k smaller than 8 returns only the closest ones.
        let top3 = index.search(&QUERIES[0], 3);
        assert_eq!(top3.len(), 3);
        assert_eq!(top3[0].1, 16);
        // k=0 and wrong dimension are rejected gracefully.
        assert!(index.search(&QUERIES[0], 0).is_empty());
        assert!(index.search(&[1.0, 2.0], 8).is_empty());
    }

    #[test]
    fn flat_l2_index_loads_and_searches() {
        let index = FaissIndex::load(&fixture("faiss_flat_sample.index")).unwrap();
        assert_eq!(index.dim(), 8);
        assert_eq!(index.ntotal(), 5);
        assert!(!index.is_ivf());
        // Brute force reference against the stored vectors.
        let query = QUERIES[0];
        let got = index.search(&query, 3);
        let mut expected: Vec<(f32, i64)> = (0..5)
            .map(|id| {
                let vector = &index.vectors[id * 8..(id + 1) * 8];
                let distance = query
                    .iter()
                    .zip(vector)
                    .map(|(a, b)| (a - b) * (a - b))
                    .sum::<f32>();
                (distance, id as i64)
            })
            .collect();
        expected.sort_by(|a, b| a.0.total_cmp(&b.0));
        expected.truncate(3);
        assert_eq!(got.len(), 3);
        for (g, e) in got.iter().zip(expected.iter()) {
            assert_eq!(g.1, e.1);
            assert!((g.0 - e.0).abs() < 1e-4);
        }
    }

    #[test]
    fn blend_matches_reference_formula_and_preserves_edges() {
        let index = FaissIndex::load(&fixture("faiss_ivf_sample.index")).unwrap();
        // Build a tiny synthetic flat index with one stored vector to test the
        // blend arithmetic exactly: frame = rate * stored + (1 - rate) * original.
        let one = FaissIndex {
            dim: 2,
            ntotal: 1,
            nprobe: 1,
            vectors: vec![2.0, -4.0],
            norms: vec![20.0],
            centroids: Vec::new(),
            centroid_norms: Vec::new(),
            lists: vec![vec![0]],
        };
        let mut feats = vec![4.0, 4.0, 0.0, 0.0];
        one.blend(&mut feats, 2, 0.75).unwrap();
        assert!((feats[0] - 2.5).abs() < 1e-6);
        assert!((feats[1] - (-2.0)).abs() < 1e-6);
        assert!((feats[2] - 1.5).abs() < 1e-6);
        assert!((feats[3] - (-3.0)).abs() < 1e-6);
        // rate 0 leaves features untouched.
        let mut untouched = vec![1.0, 2.0];
        one.blend(&mut untouched, 1, 0.0).unwrap();
        assert_eq!(untouched, vec![1.0, 2.0]);
        // Shape mismatch is an error.
        assert!(one.blend(&mut [0.0; 3], 2, 0.5).is_err());

        // Real IVF index: blending at rate 1 moves the first query frame to the
        // weighted average of its 8 neighbours (compare with the reference data).
        let mut frame: Vec<f32> = QUERIES[0].to_vec();
        let original = frame.clone();
        index.blend(&mut frame, 1, 1.0).unwrap();
        assert_ne!(frame, original);
        // The retrieved vector must be finite and close to the query (nearest
        // distances are small, around 7-16).
        assert!(frame.iter().all(|v| v.is_finite()));
        let diff: f32 = frame
            .iter()
            .zip(original.iter())
            .map(|(a, b)| (a - b) * (a - b))
            .sum();
        assert!(diff.sqrt() < 3.0, "retrieved frame moved too far: {diff}");
    }

    #[test]
    fn protect_weight_blends_only_unvoiced_frames_and_050_is_off() {
        // Off (0.5): every frame keeps the full mixed feature.
        assert_eq!(protect_weight(0.5, true), 1.0);
        assert_eq!(protect_weight(0.5, false), 1.0);
        // Below 0.5: unvoiced frames keep `protect` of the mix; voiced stay full.
        assert_eq!(protect_weight(0.33, true), 0.33);
        assert_eq!(protect_weight(0.33, false), 1.0);
        // 0 = unvoiced frames entirely original; 1.0 is clamped down to 0.5 (off).
        assert_eq!(protect_weight(0.0, true), 0.0);
        assert_eq!(protect_weight(0.0, false), 1.0);
        assert_eq!(protect_weight(1.0, true), 1.0);
        assert_eq!(protect_weight(-2.0, true), 0.0);
        // Non-finite values fall back to off.
        assert_eq!(protect_weight(f32::NAN, true), 1.0);
        assert_eq!(protect_weight(f32::INFINITY, true), 1.0);
        // End-to-end blend arithmetic on one unvoiced frame.
        let mixed = [1.0_f32, -3.0];
        let original = [5.0_f32, 1.0];
        let p = protect_weight(0.25, true);
        let out: Vec<f32> = mixed
            .iter()
            .zip(original.iter())
            .map(|(m, o)| p * m + (1.0 - p) * o)
            .collect();
        assert!((out[0] - 4.0).abs() < 1e-6);
        assert!((out[1] - 0.0).abs() < 1e-6);
        // Voiced frame: p = 1, the original feature is ignored.
        let p = protect_weight(0.25, false);
        let voiced: Vec<f32> = mixed
            .iter()
            .zip(original.iter())
            .map(|(m, o)| p * m + (1.0 - p) * o)
            .collect();
        assert_eq!(voiced, mixed);
    }

    #[test]
    fn resolve_index_prefers_manifest_then_added_file() {
        let dir = std::env::temp_dir().join(format!("vc-rvc-faiss-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut manifest = RvcManifest {
            name: "voice".into(),
            license: "MIT".into(),
            consent: "own voice".into(),
            ..RvcManifest::default()
        };
        assert_eq!(resolve_index_path(&dir, &manifest), None);
        fs::write(dir.join("other.index"), b"x").unwrap();
        assert_eq!(
            resolve_index_path(&dir, &manifest).unwrap().file_name().unwrap(),
            "other.index"
        );
        fs::write(dir.join("added_IVF4_Flat_nprobe_1_voice.index"), b"x").unwrap();
        assert_eq!(
            resolve_index_path(&dir, &manifest).unwrap().file_name().unwrap(),
            "added_IVF4_Flat_nprobe_1_voice.index"
        );
        manifest.index_file = Some("other.index".into());
        assert_eq!(
            resolve_index_path(&dir, &manifest).unwrap().file_name().unwrap(),
            "other.index"
        );
        // Manifest validation rejects paths and non-.index names.
        manifest.index_file = Some("../other.index".into());
        assert!(manifest.validate().is_err());
        manifest.index_file = Some("other.bin".into());
        assert!(manifest.validate().is_err());
        manifest.index_file = Some("other.index".into());
        manifest.validate().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsupported_index_types_fail_with_a_clear_error() {
        let dir = std::env::temp_dir().join(format!("vc-rvc-faiss-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bad.index");
        fs::write(&path, b"IwPQ\x00\x00\x00\x00rest").unwrap();
        let err = match FaissIndex::load(&path) {
            Ok(_) => panic!("PQ index should be rejected"),
            Err(err) => err,
        };
        assert!(err.contains("unsupported FAISS index type"), "{err}");
        fs::write(&path, b"IxF2").unwrap();
        assert!(FaissIndex::load(&path).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ivf_flat_sparse_list_table_is_supported() {
        // Fixture with only one non-empty inverted list: FAISS writes the
        // sparse size table (`sprs`) instead of the full `nlist` table.
        let index = FaissIndex::load(&fixture("faiss_ivf_sparse.index")).unwrap();
        assert_eq!(index.dim(), 4);
        assert_eq!(index.ntotal(), 5);
        assert_eq!(index.nprobe(), 1);
        let got = index.search(&[10.0, 0.0, 0.0, 0.0], 3);
        let ids: Vec<i64> = got.iter().map(|(_, id)| *id).collect();
        assert_eq!(ids, vec![4, 3, 1]);
        assert!((got[0].0 - 0.0125).abs() < 0.01, "{got:?}");
        // nprobe = 1 probes only the closest centroid; its list is empty here.
        assert!(index.search(&[0.0, 20.0, 0.0, 0.0], 3).is_empty());
    }
}
