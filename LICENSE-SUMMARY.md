# Licensing Summary

ShunyaPDF is designed for **permissive, commercial-friendly deployment** without copyleft (AGPL/GPL) dependencies in its default native build.

| Component | License | Notes |
|---|---|---|
| **ShunyaPDF core (`shunya_engine`, `shunya_tool`, Python wrappers)** | **MIT** | See `LICENSE`. |
| **Rust native dependencies** (`hayro-syntax`, `lopdf`, `rayon`, `flate2`/`zlib-rs`, `memmap2`, `bumpalo`, `rand`, `crc32fast`, `memchr`) | **MIT / Apache-2.0 / 0BSD / Unicode-3.0** | Full notices in `NOTICES.txt` and `ADDITIONAL-NOTICES.txt`. Zero AGPL/GPL crates. |
| **Native renderer (`native-render` / `hayro`)** | **Apache-2.0 / MIT** | See `native-render/DEPENDENCY-NOTICES.txt`. |
| **Optional `compat` feature (`bridge.c`)** | **AGPL-3.0 (external MuPDF)** | **Disabled by default.** Only compiled/linked if you explicitly pass `--features compat` and point `MUPDF_DIR` to a PyMuPDF installation. |
| **Optional PDFium renderer (`shunya_render.py`)** | **Apache-2.0 / BSD-3-Clause** | Optional runtime subprocess via `pypdfium2`; not linked into ShunyaPDF binaries. |
| **Core font metrics & glyph tables** | Permissive / Adobe AGL | See `CORE-FONT-NOTICE.txt` and `src/agl.txt`. |
| **Benchmark corpus manifest attribution** | MIT | See `PDFBLOOD-LICENSE.txt`. |
