# ShunyaPDF Architecture

This document illustrates the internal architecture of **ShunyaPDF** and how each layer fits together—from Python/CLI entrypoints down to the zero-copy Rust engines and atomic file publisher.

## System Architecture Flowchart

```mermaid
flowchart TD
    subgraph Interfaces["User & Application Interfaces"]
        PY["Python API<br/>shunyapdf.py · shunya.py · shunya_tool.py<br/>(ctypes .dylib/.so/.dll + shadow mode)"]
        CLI_E["CLI: shunya_engine<br/>text · markdown · jsonl · search · --pages"]
        CLI_T["CLI: shunya_tool<br/>edit · redact · sign · audit · scrub · create"]
        CLI_R["CLI: shunya_render<br/>pure-Rust PNG rendering"]
    end

    subgraph InputLayer["Zero-Copy Input & Safety Guards"]
        MMAP["memmap2 Mmap / SharedBytes<br/>(zero heap copy of input PDFs)"]
        GUARDS["Safety Guards<br/>512 MiB size cap · 1M object cap<br/>iterative 5M-work graph bounds<br/>signed-PDF edit refusal"]
    end

    subgraph ExtractEngine["1. Extraction, Layout & Search (shunya_engine)"]
        HS["hayro-syntax PDF Parser"]
        LEX["Tolerant Lexer (src/lex.rs)<br/>recovers unterminated hex & malformed numbers"]
        FONT["Font & CFF Engine (src/font.rs, cff.rs)<br/>CMap · ToUnicode · AGL · graceful missing-font fallback"]
        LAY["Layout & Search (src/layout.rs)<br/>Tables · Columns · Key-Values · Markdown<br/>JSONL · Bounding-Box Search"]
    end

    subgraph EditEngine["2. Low-RAM Editing & Creation (shunya_tool + vendored lopdf)"]
        LOPDF["Vendored lopdf 0.38.0<br/>SharedBytes BackingSlice (zero-copy streams)"]
        SPLIT["Subgraph-Projected Split<br/>(split_subset: no full-doc clone)"]
        ROT["Streaming Incremental Rotate<br/>(direct mmap copy + compact xref)"]
        MERGE["Merge & Compress<br/>--flatten-forms · CRC32 stream dedup"]
        CREATE["PDF Creation from Scratch<br/>from-markdown · from-images (DCTDecode)"]
    end

    subgraph SecurityEngine["3. Security, Redaction & Signing (shunya_tool)"]
        AUDIT["Deep Security Auditor (audit)<br/>nested-dict scan: JS · Launch · AA · XFA · URIs"]
        SCRUB["Privacy Scrubber (scrub)<br/>strips Info · XMP · JS · OpenAction · EmbeddedFiles"]
        REDACT["True Redaction (redact / redact-text)<br/>erases Tj/TJ text · drops vector paths<br/>zeroes 8-bit image pixels · draws black boxes"]
        SIGN["PKCS#7 CMS Sign & Verify<br/>adbe.pkcs7.detached · ByteRange tamper check<br/>X.509 CA chain via OpenSSL CMS"]
        XFA["XFA Extractor (xfa)<br/>dumps XML form packets as JSON"]
    end

    subgraph RenderEngine["4. Pure-Rust Renderer (shunya_render)"]
        HAYRO["Hayro 0.4.0 Renderer<br/>bounded DPI (36–300) · 16M pixel cap<br/>page ranges -> PNG + manifest.json"]
    end

    subgraph OutputLayer["Atomic Publishing & Outputs"]
        PUB["Atomic Publisher<br/>temp file (0600) -> sync_all -> hard_link<br/>never overwrites existing files"]
        OUT["Outputs<br/>UTF-8 Text · Markdown · JSONL · PNGs<br/>Edited / Redacted / Signed PDFs"]
    end

    PY --> CLI_E
    PY --> CLI_T
    PY --> CLI_R
    PY -. "ctypes FFI (src/ffi.rs)" .-> ExtractEngine

    CLI_E --> MMAP
    CLI_T --> MMAP
    CLI_R --> HAYRO

    MMAP --> GUARDS
    GUARDS --> HS
    GUARDS --> LOPDF

    HS --> LEX --> FONT --> LAY --> OUT

    LOPDF --> SPLIT --> PUB
    LOPDF --> ROT --> PUB
    LOPDF --> MERGE --> PUB
    CREATE --> PUB

    LOPDF --> AUDIT --> OUT
    LOPDF --> SCRUB --> PUB
    LOPDF --> REDACT --> PUB
    LAY -. "exact text bboxes" .-> REDACT
    LOPDF --> SIGN --> PUB
    LOPDF --> XFA --> OUT

    HAYRO --> OUT
    PUB --> OUT
```

## Build Evolution (v0.19.0 → v0.23.0)

```mermaid
flowchart LR
    V19["v0.19.0 Baseline<br/>Native Rust text/MD<br/>Linux-only binaries<br/>78 MB bloated zip"] -->
    V20["v0.20.0 Cleanup & Speed<br/>macOS .dylib + cargo fmt<br/>split_subset (-19% split)<br/>4.1 MB clean zip"] -->
    V21["v0.21.0 Depth & Safety<br/>bbox search · --pages<br/>audit · scrub · watermark · crop<br/>iterative DoS bounds · MIT LICENSE"] -->
    V22["v0.22.0 Render & Low-RAM<br/>Pure-Rust Hayro renderer<br/>true text/area redaction<br/>mmap streaming rotate · signatures"] -->
    V23["v0.23.0 Full Engine<br/>vector + image-pixel redaction<br/>PKCS#7 sign & verify · XFA<br/>from-markdown/images · dedup compress<br/>parser recovery · pyproject.toml"]
```

## Directory Map

| Path | Role |
|---|---|
| `src/lib.rs`, `src/lex.rs`, `src/font.rs`, `src/cff.rs`, `src/layout.rs` | Pure-Rust extraction, tolerant lexer, font/CMap decoder, layout & search engine |
| `src/main.rs`, `src/ffi.rs` | `shunya_engine` CLI and C ABI (`libshunya_engine.dylib/.so/.dll`) |
| `src/bin/shunya_tool.rs` | Editing, redaction, signing, auditing, scrubbing, creation, compression toolkit |
| `vendor/lopdf/` | Patched `lopdf 0.38.0` with `SharedBytes` zero-copy mmap stream backing |
| `native-render/` | Independent `shunya_render` pure-Rust renderer (`hayro 0.4.0`) |
| `shunyapdf.py`, `shunya.py`, `shunya_tool.py`, `pyproject.toml` | Cross-platform Python API & PEP-621 package manifest |
| `LICENSE`, `LICENSE-SUMMARY.md` | MIT license & zero-AGPL dependency summary |
