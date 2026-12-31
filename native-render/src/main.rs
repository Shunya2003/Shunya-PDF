//! Independent pure-Rust PDF rendering adapter (Hayro 0.4.0). No PDFium or MuPDF dependency.
use hayro::{render, InterpreterSettings, Pdf, RenderSettings};
use std::{collections::BTreeSet, error::Error, fs, io::Write, path::Path};

fn parse_pages(spec: &str, total: usize) -> Result<Vec<usize>, Box<dyn Error>> {
    if spec == "all" {
        return Ok((0..total).collect());
    }
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (a, b) = if let Some((s, e)) = part.split_once('-') {
            let start = s.trim().parse::<usize>()?;
            let end = if e.trim() == "end" {
                total
            } else {
                e.trim().parse::<usize>()?
            };
            (start, end)
        } else {
            let p = if part == "end" {
                total
            } else {
                part.parse::<usize>()?
            };
            (p, p)
        };
        if a == 0 || b == 0 || a > total || b > total || a > b {
            return Err("page outside range".into());
        }
        for p in a..=b {
            if seen.insert(p - 1) {
                out.push(p - 1);
            }
        }
    }
    if out.is_empty() {
        return Err("empty page selection".into());
    }
    Ok(out)
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--version") {
        println!(
            "shunya_render {} (Hayro 0.4.0)",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    if args.len() < 2 || args.len() > 4 {
        return Err(
            "usage: shunya_render IN.pdf NEW_DIRECTORY [dpi=150] [all|page-spec e.g. 1-3,5]"
                .into(),
        );
    }
    let dpi: f32 = args.get(2).map(|s| s.parse()).transpose()?.unwrap_or(150.);
    if !dpi.is_finite() || !(36. ..=300.).contains(&dpi) {
        return Err("DPI must be 36–300".into());
    }
    if fs::metadata(&args[0])?.len() > 128 * 1024 * 1024 {
        return Err("128 MiB input limit".into());
    }
    let pdf =
        Pdf::new(std::sync::Arc::new(fs::read(&args[0])?)).map_err(|e| format!("PDF load: {e:?}"))?;
    let pages = pdf.pages();
    let selected = parse_pages(args.get(3).map(String::as_str).unwrap_or("all"), pages.len())?;
    if selected.is_empty() || selected.len() > 10_000 {
        return Err("invalid page count".into());
    }
    let scale = dpi / 72.;
    let mut dimensions = Vec::with_capacity(selected.len());
    for &i in &selected {
        let page = pages.get(i).ok_or("page outside range")?;
        let (w, h) = page.render_dimensions();
        let (w, h) = ((w * scale).ceil(), (h * scale).ceil());
        if !w.is_finite()
            || !h.is_finite()
            || w < 1.
            || h < 1.
            || w > 8192.
            || h > 8192.
            || w * h > 16_000_000.
        {
            return Err("render pixel limit".into());
        }
        dimensions.push((w as u16, h as u16));
    }
    let dir = Path::new(&args[1]);
    fs::create_dir(dir)?;
    let result = (|| -> Result<(), Box<dyn Error>> {
        let mut records = Vec::with_capacity(selected.len());
        let settings = InterpreterSettings::default();
        for (&i, &(w, h)) in selected.iter().zip(&dimensions) {
            let config = RenderSettings {
                x_scale: scale,
                y_scale: scale,
                width: Some(w),
                height: Some(h),
            };
            let pix = render(&pages[i], &settings, &config);
            let name = format!("page-{:04}.png", i + 1);
            let mut f = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(dir.join(&name))?;
            f.write_all(&pix.take_png())?;
            records.push(format!(
                "{{\"page\":{},\"width\":{w},\"height\":{h},\"file\":\"{name}\"}}",
                i + 1
            ));
        }
        fs::write(
            dir.join("manifest.json"),
            format!(
                "{{\"backend\":\"hayro-0.4.0\",\"pages\":[{}]}}",
                records.join(",")
            ),
        )?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(dir);
    }
    result
}
