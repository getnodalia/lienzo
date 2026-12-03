// SPDX-License-Identifier: MIT OR Apache-2.0
//! Writes generated documents as PSD files, with our own flattened rendering of each next to it,
//! so that independent readers (psd-tools, ImageMagick; see `scripts/psd-cross-check.py`) can open
//! them and compare. Opt-in: set `LIENZO_PSD_DUMP_DIR` and run with `--ignored`.

use crate::common::*;
use lienzo_color::{ColorMode, SampleType};
use lienzo_io::*;

#[test]
#[ignore = "writes files for scripts/psd-cross-check.py; set LIENZO_PSD_DUMP_DIR"]
fn dump_generated_psds_for_external_readers() {
    let Some(dir) = std::env::var_os("LIENZO_PSD_DUMP_DIR") else { return };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("dump dir");
    // `extras` adds an invented ICC profile that no reader can parse; it is not a real file's.
    let all = Features { extras: false, ..Features::ALL };
    let cases: &[(&str, ColorMode, SampleType, Features)] = &[
        ("rgb8_all", ColorMode::Rgb, SampleType::U8, all),
        ("rgb16_all", ColorMode::Rgb, SampleType::U16, all),
        ("rgb32_all", ColorMode::Rgb, SampleType::F32, all),
        ("gray8_all", ColorMode::Grayscale, SampleType::U8, all),
        ("gray16_all", ColorMode::Grayscale, SampleType::U16, all),
        ("cmyk8_all", ColorMode::Cmyk, SampleType::U8, all),
        ("cmyk16_all", ColorMode::Cmyk, SampleType::U16, all),
        ("lab8_all", ColorMode::Lab, SampleType::U8, all),
        ("rgb8_pixels", ColorMode::Rgb, SampleType::U8, Features::PIXELS),
        ("rgb16_pixels", ColorMode::Rgb, SampleType::U16, Features::PIXELS),
    ];
    for (name, mode, depth, features) in cases {
        let doc = gen_doc(*mode, *depth, *features);
        for ext in ["psd", "psb"] {
            let bytes = export(&doc, &format!("x.{ext}"), &ExportOptions { force_psb: ext == "psb", ..Default::default() }).expect("export").bytes;
            std::fs::write(dir.join(format!("{name}.{ext}")), bytes).expect("write psd");
        }
        let px = lienzo_compose::flatten(&doc).into_px();
        let rgba: Vec<u8> = px.iter().flat_map(|p| p.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)).collect();
        std::fs::write(dir.join(format!("{name}.rgba8")), rgba).expect("write reference");
    }
}

/// `LIENZO_PSD_FILES` (paths separated by `:`) → `<LIENZO_PSD_DUMP_DIR>/<stem>.ours.rgba8`, our
/// flatten of each file in the document's own colour space, as the corpus oracle compares it, so
/// that a picture of what differs from Photoshop's merged image can be drawn.
#[test]
#[ignore = "development aid: set LIENZO_PSD_FILES and LIENZO_PSD_DUMP_DIR"]
fn dump_flatten_of_files() {
    let (Some(files), Some(dir)) = (std::env::var_os("LIENZO_PSD_FILES"), std::env::var_os("LIENZO_PSD_DUMP_DIR")) else { return };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("dump dir");
    for path in std::env::split_paths(&files).filter(|p| !p.as_os_str().is_empty()) {
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let bytes = std::fs::read(&path).expect("read file");
        let doc = import(&path.display().to_string(), &bytes).expect("import").document;
        let (w, h) = (doc.size.width, doc.size.height);
        let px = lienzo_compose::flatten(&doc).into_px();
        let mut out = format!("{w} {h}\n").into_bytes();
        out.extend(px.iter().flat_map(|p| p.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)));
        std::fs::write(dir.join(format!("{name}.ours.rgba8")), out).expect("write");
    }
}
