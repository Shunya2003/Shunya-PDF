use rayon::prelude::*;
use std::{
    collections::BTreeSet,
    io::{self, Write},
    path::PathBuf,
};

fn parse_page_filter(spec: &str) -> Result<BTreeSet<usize>, String> {
    let mut set = BTreeSet::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((a, b)) = part.split_once('-') {
            let start: usize = a.trim().parse().map_err(|_| "invalid page range start")?;
            let end: usize = b.trim().parse().map_err(|_| "invalid page range end")?;
            if start == 0 || end < start || end - start > 100_000 {
                return Err("invalid page range".into());
            }
            for p in start..=end {
                set.insert(p);
            }
        } else {
            let p: usize = part.parse().map_err(|_| "invalid page number")?;
            if p == 0 {
                return Err("page numbers start at 1".into());
            }
            set.insert(p);
        }
    }
    if set.is_empty() {
        return Err("empty page filter".into());
    }
    Ok(set)
}

fn main() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let mode = args
        .next()
        .ok_or("expected text, markdown, jsonl, text-stream, or search")?;
    if mode == "--version" {
        println!("shunya_engine {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let mut page_filter: Option<BTreeSet<usize>> = None;
    let mut query: Option<String> = None;
    let mut case_sensitive = false;
    let mut paths: Vec<PathBuf> = Vec::new();
    while let Some(arg) = args.next() {
        if arg == "--pages" {
            let spec = args
                .next()
                .ok_or("--pages requires a page specification (e.g. 1-5,10)")?;
            let s = spec.to_str().ok_or("invalid UTF-8 in --pages")?;
            page_filter = Some(parse_page_filter(s)?);
        } else if arg == "--case-sensitive" {
            case_sensitive = true;
        } else if mode == "search" && query.is_none() {
            query = Some(
                arg.to_str()
                    .ok_or("invalid UTF-8 in search query")?
                    .to_string(),
            );
        } else {
            paths.push(PathBuf::from(arg));
        }
    }
    if paths.is_empty() {
        return Err("no input PDFs".into());
    }
    if mode == "search" {
        let q = query.ok_or("search requires a query string and at least one PDF")?;
        let mut out = io::BufWriter::new(io::stdout().lock());
        for p in &paths {
            let mut index = 0usize;
            let mut visit = |page: shunya_engine::Page| {
                index += 1;
                if page_filter.as_ref().is_some_and(|f| !f.contains(&index)) {
                    return Ok(());
                }
                for hit in page.search(index, &q, case_sensitive) {
                    writeln!(out, "{hit}").map_err(|_| "output write")?;
                }
                Ok(())
            };
            if std::env::var_os("SHUNYA_SAFE_READ").is_some() {
                shunya_engine::visit_owned_options(
                    std::fs::read(p).map_err(|e| e.to_string())?,
                    false,
                    false,
                    &mut visit,
                )
            } else {
                let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
                unsafe { shunya_engine::visit_file_map_options(&f, false, false, &mut visit) }
            }
            .map_err(|e| format!("{}: {e}", p.display()))?;
        }
        out.flush().map_err(|e| e.to_string())?;
        return Ok(());
    }
    let framed = std::env::var_os("SHUNYA_FRAMED").is_some();
    // Normal single-file CLI text and JSONL stream page-by-page. Framed output
    // remains atomic for legacy consumers. A failed stream may contain earlier pages;
    // callers must check the process exit code.
    if paths.len() == 1
        && !framed
        && (mode == "text"
            || mode == "text-stream"
            || mode == "jsonl"
            || mode == "jsonl-recover"
            || mode == "markdown")
    {
        let mut out = io::BufWriter::new(io::stdout().lock());
        let recover = mode == "jsonl-recover";
        let json = mode == "jsonl" || recover;
        let mut index = 0;
        let mut emitted = 0;
        let mut visit = |page: shunya_engine::Page| {
            index += 1;
            if page_filter.as_ref().is_some_and(|f| !f.contains(&index)) {
                return Ok(());
            }
            let value = if json {
                page.json(index)
            } else if mode == "markdown" {
                page.markdown()
            } else {
                page.text()
            };
            if json {
                writeln!(out, "{value}").map_err(|_| "output write")?;
            } else {
                if emitted > 0 {
                    out.write_all(b"\x0c").map_err(|_| "output write")?;
                }
                out.write_all(value.as_bytes())
                    .map_err(|_| "output write")?;
            }
            emitted += 1;
            Ok(())
        };
        let p = &paths[0];
        if std::env::var_os("SHUNYA_SAFE_READ").is_some() {
            shunya_engine::visit_owned_options(
                std::fs::read(p).map_err(|e| e.to_string())?,
                recover,
                json || mode == "markdown",
                &mut visit,
            )
        } else {
            let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
            unsafe {
                shunya_engine::visit_file_map_options(
                    &f,
                    recover,
                    json || mode == "markdown",
                    &mut visit,
                )
            }
        }
        .map_err(|e| format!("{}: {e}", p.display()))?;
        out.flush().map_err(|e| e.to_string())?;
        eprintln!("{index} pages {}", p.display());
        return Ok(());
    }
    if mode == "jsonl" || mode == "jsonl-recover" || mode == "text-stream" {
        return Err("streaming modes require one input and no SHUNYA_FRAMED".into());
    }
    let extract = |p: &PathBuf| {
        #[cfg(feature = "compat")]
        if mode == "compat" {
            return shunya_engine::compat::read(p);
        }
        if mode != "text" && mode != "markdown" {
            return Err("bad mode".into());
        }
        let convert = |page: shunya_engine::Page| {
            if mode == "markdown" {
                page.markdown()
            } else {
                page.text()
            }
        };
        let result = if std::env::var_os("SHUNYA_SAFE_READ").is_some() {
            shunya_engine::parse_map_layout(
                std::fs::read(p).map_err(|e| e.to_string())?,
                mode == "markdown",
                convert,
            )
        } else {
            let pdf = std::fs::File::open(p).map_err(|e| e.to_string())?;
            // CLI input files must remain unchanged during extraction.
            unsafe { shunya_engine::parse_file_map_layout(&pdf, mode == "markdown", convert) }
        };
        result.map_err(|e| format!("{}: {e}", p.display()))
    };
    let results: Vec<Result<Vec<String>, String>> = if paths.len() == 1 {
        vec![extract(&paths[0])]
    } else {
        paths.par_iter().map(extract).collect()
    };
    let mut out = io::BufWriter::new(io::stdout().lock());
    for (p, r) in paths.iter().zip(results) {
        match r {
            Ok(pages) => {
                if framed {
                    out.write_all(&(pages.len() as u32).to_le_bytes())
                        .map_err(|e| e.to_string())?;
                    for page in pages {
                        out.write_all(&(page.len() as u64).to_le_bytes())
                            .and_then(|_| out.write_all(page.as_bytes()))
                            .map_err(|e| e.to_string())?;
                    }
                    continue;
                }
                writeln!(io::stderr(), "{} pages {}", pages.len(), p.display()).ok();
                for (i, page) in pages.iter().enumerate() {
                    if i > 0 {
                        out.write_all(b"\x0c").map_err(|e| e.to_string())?;
                    }
                    out.write_all(page.as_bytes()).map_err(|e| e.to_string())?;
                }
            }
            Err(e) => {
                eprintln!("{e}");
                return Err(e);
            }
        }
    }
    out.flush().map_err(|e| e.to_string())
}
