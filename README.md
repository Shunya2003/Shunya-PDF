# ShunyaPDF

Fast, lightweight, **MIT-licensed** native Rust PDF engine: text & Markdown extraction, full-text search, pure-Rust rendering, true text/vector/image-pixel redaction, PKCS#7 cryptographic signing & verification, PDF creation from Markdown/images, XFA extraction, stream-dedup compression, security auditing, and low-RAM mmap editing. Zero AGPL/GPL dependencies in the default native build.

## Highlights

* **Vector & image-region redaction (`redact`):** In addition to erasing matching text operators and annotations, `redact` now strips intersecting vector drawing paths (`m`/`l`/`re`/`c` → `S`/`f`/`B`) and physically zeroes intersecting pixel regions inside 8-bit RGB/Grayscale/CMYK raster image XObjects.
* **Cryptographic PKCS#7 signing & verification (`sign`, `verify-signatures`):** Creates Adobe-compatible `adbe.pkcs7.detached` PDF signatures with exact `/ByteRange` + SHA-256 CMS DER blobs, and verifies cryptographic digest integrity, optional X.509 CA chain, and full-file tamper coverage.
* **PDF creation from scratch (`from-markdown`, `from-images`):** Generates multi-page Letter PDFs from Markdown (headings, wrapped paragraphs, lists, code blocks, rules, page numbers) and embeds JPEGs zero-recompression via `/DCTDecode`.
* **XFA extraction & AcroForm-friendly merge (`xfa`, `merge --flatten-forms`):** Extracts XFA XML form packets as JSON and supports auto-flattening interactive forms during merge.
* **Stream-deduplicating compression (`compress`):** Deduplicates identical indirect streams across the document via CRC32 + exact byte/dict match, Flate-compresses, and prunes orphaned objects.
* **Parser tolerance hardening:** Recovers gracefully from unterminated hex strings, malformed numbers (`--5`, `1.2.3`), and missing font dictionary references.
* **Python packaging (`pyproject.toml`):** Standard PEP-621 package layout (`pip install .`).

## Quick start

```sh
bin/shunya_engine text --pages 1-3 input.pdf
bin/shunya_engine markdown input.pdf
bin/shunya_engine search "Total" input.pdf
bin/shunya_render input.pdf out_pngs 150 1-3

bin/shunya_tool from-markdown README.md manual.pdf
bin/shunya_tool from-images album.pdf photo1.jpg photo2.jpg
bin/shunya_tool sign manual.pdf signed.pdf cert.pem key.pem "Approved" "NYC"
bin/shunya_tool verify-signatures signed.pdf ca.pem
bin/shunya_tool redact manual.pdf redacted.pdf 72,700,300,740 1
bin/shunya_tool redact-text manual.pdf redacted2.pdf "SECRET"
bin/shunya_tool audit input.pdf
bin/shunya_tool scrub input.pdf clean.pdf
bin/shunya_tool xfa form.pdf
bin/shunya_tool compress merged.pdf compact.pdf
bin/shunya_tool merge --flatten-forms combined.pdf a.pdf b.pdf
```

## Build & install

```sh
cargo build --locked --release
cargo test --locked --release
(cd native-render && cargo build --locked --release)
pip install .
```

## Licensing & Architecture

* **Architecture flowchart:** See `ARCHITECTURE.md` for the full system architecture and v0.19 → v0.23 build evolution diagrams.
* **Licensing:** MIT licensed — see `LICENSE` and `LICENSE-SUMMARY.md`.
