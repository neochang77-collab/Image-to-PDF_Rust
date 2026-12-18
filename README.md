# Image to PDF — Rust edition

Native rewrite of the Python/PySide6 app. Same features, one small `.exe`, no Python/Qt runtime, instant start.

## Build the exe (Windows)
1. Install Rust from https://rustup.rs (default MSVC toolchain).
2. Double-click `build.bat`  (or `cargo build --release`).
3. Result: `target\release\ImageToPDF.exe` (single file, ~5 MB, no installer needed).

No Windows machine? Push this folder to GitHub: `.github/workflows/build.yml` builds the exe and attaches it as a downloadable artifact.
On Linux/macOS: `cargo install cargo-xwin && cargo xwin build --release --target x86_64-pc-windows-msvc`.

## Layout
- `src/layout.rs`  page / margin / shrink / enlarge / centre maths (unit-tested)
- `src/natural.rs` natural sort (unit-tested)
- `src/jpeg.rs`    JPEG metadata stripper for lossless passthrough (unit-tested)
- `src/pdf.rs`     streaming PDF writer, shared ICC profiles (unit-tested, xref verified)
- `src/engine.rs`  decode, smallest-faithful encoding, parallel per-image preparation (rayon)
- `src/main.rs`    egui UI (dark Fluent look, 2-column responsive settings, drag & drop, context menu)

## Differences from the Python build
- Not supported: HEIC/HEIF, AVIF, DNG (need C libraries; clear error shown). Everything else decodes: BMP GIF JPG PNG TIFF WebP.
- Pure-black/white scans use Flate+PNG predictor, not CCITT G4 (output can be larger for 1-bit scans).
- CMYK conversion is stored losslessly (Flate) rather than as JPEG.
- Mica backdrop / Segoe icon glyphs replaced by a solid dark theme with plain symbols.
- A failed run in single-PDF mode deletes the half-written PDF.
