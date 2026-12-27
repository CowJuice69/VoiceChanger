//! Build script for the VoiceChanger app.
//!
//! - Bakes `assets/icon_64.png` into raw RGBA pixels (`window_icon.rgba` in
//!   `OUT_DIR`) for the runtime window icon (`ViewportBuilder::with_icon`).
//! - On Windows, embeds `assets/icon.ico` and the version strings into the
//!   executable (`voicechanger.exe`) so Explorer, the taskbar, shortcuts and
//!   the UAC prompt show the VoiceChanger logo instead of the generic icon.

use std::fs::File;
use std::io::{BufReader, Write};
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon_64.png");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    // Runtime window icon: 64x64 RGBA8 PNG -> raw RGBA bytes for `egui::IconData`.
    let icon_path = Path::new("assets/icon_64.png");
    let file = File::open(icon_path).expect("open crates/vc-app/assets/icon_64.png");
    let decoder = png::Decoder::new(BufReader::new(file));
    let mut reader = decoder.read_info().expect("decode assets/icon_64.png header");
    let mut buffer = vec![0u8; reader.output_buffer_size().expect("icon buffer size")];
    let info = reader.next_frame(&mut buffer).expect("decode assets/icon_64.png");
    assert_eq!((info.width, info.height), (64, 64), "assets/icon_64.png must be 64x64");
    assert_eq!(info.color_type, png::ColorType::Rgba, "assets/icon_64.png must be RGBA");
    assert_eq!(info.bit_depth, png::BitDepth::Eight, "assets/icon_64.png must be 8-bit RGBA");
    let out_dir = std::env::var_os("OUT_DIR").expect("OUT_DIR is set by Cargo");
    let out_path = Path::new(&out_dir).join("window_icon.rgba");
    let mut out = File::create(&out_path).expect("create window_icon.rgba in OUT_DIR");
    out.write_all(&buffer[..info.buffer_size()]).expect("write window_icon.rgba");

    // Windows executable resource: icon + version info.
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico")
            .set("ProductName", "VoiceChanger")
            .set("FileDescription", "VoiceChanger — real-time voice changer")
            .set("OriginalFilename", "voicechanger.exe")
            .set("LegalCopyright", "Copyright (c) 2026 CowJuice69 - MIT License")
            .set("ProductVersion", env!("CARGO_PKG_VERSION"))
            .set("FileVersion", env!("CARGO_PKG_VERSION"));
        res.compile().expect(
            "failed to embed the Windows icon resource; make sure the Windows SDK (rc.exe) is installed",
        );
    }
}
