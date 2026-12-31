use crate::lex::{Lexer, T};
use bumpalo::Bump;
use hayro_syntax::object::{Array, Dict, Name, Object, Stream};
use std::{collections::HashMap, sync::LazyLock};
static AGL: LazyLock<HashMap<&str, String>> = LazyLock::new(|| {
    include_str!("agl.txt")
        .lines()
        .filter(|s| !s.starts_with('#'))
        .filter_map(|s| {
            let (k, v) = s.split_once(';')?;
            Some((
                k,
                v.split_whitespace()
                    .filter_map(|s| char::from_u32(u32::from_str_radix(s, 16).ok()?))
                    .collect(),
            ))
        })
        .collect()
});
fn glyph(name: &str) -> String {
    if name.starts_with("uni")
        && name.len() != 7
        && name[3..].bytes().all(|v| v.is_ascii_hexdigit())
    {
        return "�".into();
    }
    let key = name.split('.').next().unwrap_or("");
    if let Some(s) = AGL.get(key) {
        return s.clone();
    }
    if let Some(v) = key.strip_prefix("uni").or_else(|| key.strip_prefix("u")) {
        if let Some(ch) = u32::from_str_radix(v, 16).ok().and_then(char::from_u32) {
            return ch.to_string();
        }
    }
    match key {
        "check" => "✓",
        "a23" => "\u{17}",
        "greaterorsimilar" => "≳",
        "lscript" => "ℓ",
        "notsatisfies" => "⊭",
        "lessorequalslant" => "⩽",
        "greaterorequalslant" => "⩾",
        "lessorsimilar" => "≲",
        "arrowparrrightleft" => "⇄",
        "circlecopyrt" => "⃝",
        "owner" => "∋",
        "square" => "□",
        "latticetop" => "⊤",
        "latticebottom" => "⊥",
        "notexistential" => "∄",
        "rho1" => "ϱ",
        "measuredangle" => "∡",
        "Rfractur" => "ℜ",
        "Ifractur" => "ℑ",
        "squaresolid" => "■",
        "planckover2pi1" => "ℏ",
        "subsetnoteql" => "⊊",
        "supersetnoteql" => "⊋",
        "star" => "⋆",
        "circledot" => "⊙",
        "angbracketleft" => "⟨",
        "angbracketright" => "⟩",
        "prime" => "′",
        "lessmuch" => "≪",
        "greatermuch" => "≫",
        "lessorapproxeql" => "⪅",
        "defines" => "≜",
        "negationslash" => "̸",
        "bardbl" => "∥",
        "epsilon1" => "ϵ",
        "triangle" => "△",
        "vector" => "⃗",
        _ => "�",
    }
    .into()
}
fn id(b: &[u8]) -> Option<u16> {
    match b {
        [a] => Some(*a as u16),
        [a, b] => Some(u16::from_be_bytes([*a, *b])),
        _ => None,
    }
}
pub fn utf(b: &[u8]) -> String {
    char::decode_utf16(b.chunks_exact(2).map(|v| u16::from_be_bytes([v[0], v[1]])))
        .map(|x| x.unwrap_or('�'))
        .collect()
}

fn cmap(bytes: &[u8], map: &mut HashMap<u16, String>) -> Option<()> {
    cmap_impl(bytes, map, false)
}
fn cmap_impl(bytes: &[u8], map: &mut HashMap<u16, String>, controls_as_spaces: bool) -> Option<()> {
    let decode = |v: &[u8]| {
        let text = utf(v);
        if controls_as_spaces && matches!(text.as_bytes(), [8..=13]) {
            " ".into()
        } else {
            text
        }
    };
    let arena = Bump::new();
    let mut lex = Lexer {
        data: bytes,
        arena: &arena,
    };
    let mut count = 0;
    while let Some(t) = lex.next().ok()? {
        let range = match t {
            T::Op(b"beginbfchar") => false,
            T::Op(b"beginbfrange") => true,
            _ => continue,
        };
        while let Some(T::Str(src)) = lex.next().ok()? {
            let start = id(src)?;
            let end = if range {
                let T::Str(b) = lex.next().ok()?? else {
                    return None;
                };
                id(b)?
            } else {
                start
            };
            if end < start {
                return None;
            }
            count += end as usize - start as usize + 1;
            if count > 131072 {
                return None;
            }
            match lex.next().ok()?? {
                T::Str(b) => {
                    // Empty destinations occur in producer-generated CMaps.
                    // Leave these codes unmapped, but continue reading later mappings.
                    if b.is_empty() {
                        continue;
                    }
                    if b.len() > 128 || b.len() % 2 != 0 {
                        return None;
                    }
                    let mut value = b.to_vec();
                    for k in start..=end {
                        if value != [0, 0]
                            || !map
                                .get(&k)
                                .is_some_and(|v| v.chars().any(|c| !c.is_control() && c != '�'))
                        {
                            map.insert(k, decode(&value));
                        }
                        if k != end {
                            // PDF bfrange destination strings are incremented as big-endian bytes.
                            for octet in value.iter_mut().rev() {
                                *octet = octet.wrapping_add(1);
                                if *octet != 0 {
                                    break;
                                }
                            }
                        }
                    }
                }
                T::Op(b"[") => {
                    for k in start..=end {
                        let T::Str(b) = lex.next().ok()?? else {
                            return None;
                        };
                        if b.len() > 128 || b.len() % 2 != 0 {
                            return None;
                        }
                        if !b.is_empty() {
                            map.insert(k, decode(b));
                        }
                    }
                    if !matches!(lex.next().ok()?, Some(T::Op(b"]"))) {
                        return None;
                    }
                }
                _ => return None,
            }
        }
    }
    Some(())
}
// Standard 14 Latin base font advances are defined even when Widths is absent.
static CORE_WIDTHS: LazyLock<HashMap<&str, HashMap<char, f32>>> = LazyLock::new(|| {
    include_str!("core_widths.txt")
        .lines()
        .filter(|s| !s.starts_with('#'))
        .filter_map(|line| {
            let (name, entries) = line.split_once(' ')?;
            let widths = entries
                .split_whitespace()
                .filter_map(|pair| {
                    let (k, v) = pair.split_once(':')?;
                    Some((
                        char::from_u32(u32::from_str_radix(k, 16).ok()?)?,
                        v.parse::<f32>().ok()? / 1000.,
                    ))
                })
                .collect();
            Some((name, widths))
        })
        .collect()
});
pub struct Font {
    pub low: Vec<(String, f32)>,
    pub overhang: f32,
    pub wide: bool,
    pub gbk: bool,
    pub vertical: bool,
    pub vertical_default: (f32, f32),
    pub vertical_metrics: HashMap<u16, (f32, f32, f32)>,
    pub map: HashMap<u16, String>,
    pub widths: HashMap<u16, f32>,
    pub default: f32,
    pub issues: bool,
}
impl Font {
    pub fn load(d: Dict) -> Self {
        let name = d.get::<Name>(b"Encoding".as_slice());
        let enc = d.get::<Dict>(b"Encoding".as_slice()).unwrap_or_default();
        let base = name.or_else(|| enc.get::<Name>(b"BaseEncoding".as_slice()));
        let vertical = base
            .as_ref()
            .is_some_and(|v| matches!(v.as_str(), "Identity-V" | "GBK-EUC-V"));
        let mut vertical_default = (0.88, -1.);
        let mut vertical_metrics = HashMap::new();
        let gbk = base
            .as_ref()
            .is_some_and(|v| matches!(v.as_str(), "GBK-EUC-H" | "GBK-EUC-V"))
            && !d.contains_key(b"ToUnicode".as_slice());
        let mut wide = d
            .get::<Name>(b"Subtype".as_slice())
            .is_some_and(|v| v.as_str() == "Type0");
        let overhang = d
            .get::<Dict>(b"FontDescriptor".as_slice())
            .and_then(|fd| fd.get::<f32>(b"ItalicAngle".as_slice()))
            .map_or(0., |angle| (-angle).to_radians().tan().clamp(0., 0.5));
        let matrix = d
            .get::<Array>(b"FontMatrix".as_slice())
            .and_then(|m| m.iter::<f32>().next());
        let mut map = HashMap::new();
        let mut widths = HashMap::new();
        let mut issues = false;
        let mut default = if wide { 1.0 } else { 0.5 };
        if !wide {
            let codes = match base.as_ref().map(Name::as_str) {
                Some("MacRomanEncoding") => include_str!("mac_roman.txt"),
                Some("WinAnsiEncoding") => include_str!("cp1252.txt"),
                None if d
                    .get::<Name>(b"Subtype".as_slice())
                    .is_some_and(|n| n.as_str() == "TrueType") =>
                {
                    include_str!("cp1252.txt")
                }
                _ => include_str!("standard.txt"),
            };
            for (i, word) in codes.split_whitespace().enumerate() {
                if let Some(c) = u32::from_str_radix(word, 16).ok().and_then(char::from_u32) {
                    map.insert(i as u16, c.to_string());
                }
            }
            if base
                .as_ref()
                .is_some_and(|b| b.as_str() == "WinAnsiEncoding")
            {
                for k in [127, 129, 141, 143, 144, 157] {
                    map.insert(k, "•".into());
                }
                map.insert(160, " ".into());
                map.insert(173, "-".into());
            }
            if !d.contains_key(b"Encoding".as_slice()) {
                if let Some(raw) = d
                    .get::<Dict>(b"FontDescriptor".as_slice())
                    .and_then(|fd| fd.get::<Stream>(b"FontFile3".as_slice()))
                    .and_then(|st| st.decoded().ok())
                {
                    if let Some(names) = crate::cff::names(&raw) {
                        for (code, name) in names {
                            map.insert(code, glyph(name));
                        }
                    }
                }
                if let Some(raw) = d
                    .get::<Dict>(b"FontDescriptor".as_slice())
                    .and_then(|fd| fd.get::<Stream>(b"FontFile".as_slice()))
                    .and_then(|st| st.decoded().ok())
                {
                    let end = memchr::memmem::find(&raw, b"eexec").unwrap_or(raw.len());
                    let mut parts = raw[..end]
                        .split(|b| b.is_ascii_whitespace())
                        .filter(|p| !p.is_empty());
                    while let Some(word) = parts.next() {
                        if word == b"dup" {
                            let Some(code) = parts
                                .next()
                                .and_then(|n| std::str::from_utf8(n).ok())
                                .and_then(|s| s.parse::<u8>().ok())
                            else {
                                continue;
                            };
                            if let Some(g) = parts
                                .next()
                                .and_then(|s| s.strip_prefix(b"/"))
                                .and_then(|s| std::str::from_utf8(s).ok())
                            {
                                map.insert(code as u16, glyph(g));
                            }
                        }
                    }
                }
            }
            if let Some(arr) = enc.get::<Array>(b"Differences".as_slice()) {
                let mut index = 0;
                for o in arr.iter::<Object>() {
                    match o {
                        Object::Number(n) => index = n.as_i32(),
                        Object::Name(name) if (0..256).contains(&index) => {
                            map.insert(index as u16, glyph(name.as_str()));
                            index += 1
                        }
                        _ => {}
                    }
                }
            }
            let first = d.get::<f32>(b"FirstChar".as_slice()).unwrap_or(0.) as u16;
            if let Some(a) = d.get::<Array>(b"Widths".as_slice()) {
                default = d
                    .get::<Dict>(b"FontDescriptor".as_slice())
                    .and_then(|fd| fd.get::<f32>(b"MissingWidth".as_slice()))
                    .unwrap_or(0.)
                    / 1000.;
                for (i, w) in a.iter::<f32>().take(256).enumerate() {
                    widths.insert(
                        first.saturating_add(i as u16),
                        matrix.map_or(w.round() / 1000., |scale| scale * w),
                    );
                }
            } else if let Some(basefont) = d.get::<Name>(b"BaseFont".as_slice()) {
                if let Some(metrics) = CORE_WIDTHS.get(basefont.as_str()) {
                    for (&code, text) in &map {
                        let mut chars = text.chars();
                        if let Some(c) = chars.next().filter(|_| chars.next().is_none()) {
                            if let Some(w) = metrics.get(&c) {
                                widths.insert(code, *w);
                            }
                        }
                    }
                }
            }
        } else if let Some(desc) = d
            .get::<Array>(b"DescendantFonts".as_slice())
            .and_then(|a| a.iter::<Dict>().next())
        {
            if base
                .as_ref()
                .is_some_and(|n| matches!(n.as_str(), "H" | "V"))
                && !desc.contains_key(b"FontDescriptor".as_slice())
                && !d.contains_key(b"ToUnicode".as_slice())
            {
                // Unresolved legacy CMap and no font program. Preserve individual character codes.
                wide = false;
                if let Some(metrics) = CORE_WIDTHS.get("Times-Roman") {
                    for (&c, &w) in metrics {
                        if c.is_ascii() {
                            widths.insert(c as u16, w);
                        }
                    }
                }
                issues = true;
            } else if !d.contains_key(b"ToUnicode".as_slice())
                && desc
                    .get::<Dict>(b"CIDSystemInfo".as_slice())
                    .and_then(|v| v.get::<hayro_syntax::object::String>(b"Ordering".as_slice()))
                    .is_some_and(|s| s.get().as_ref() == b"Japan1")
            {
                static JP: LazyLock<HashMap<u16, String>> = LazyLock::new(|| {
                    let mut m = HashMap::new();
                    cmap(include_bytes!("japan.txt"), &mut m);
                    m
                });
                map = JP.clone();
                for v in map.values_mut() {
                    v.retain(|c| !(0xe0100..=0xe01ef).contains(&(c as u32)));
                }
            }
            default = desc.get::<f32>(b"DW".as_slice()).unwrap_or(1000.) / 1000.;
            if vertical {
                if let Some(a) = desc.get::<Array>(b"DW2".as_slice()) {
                    let v: Vec<_> = a.iter::<f32>().take(2).collect();
                    if let [y, w] = v[..] {
                        vertical_default = (y / 1000., w / 1000.);
                    }
                }
                if let Some(a) = desc.get::<Array>(b"W2".as_slice()) {
                    let mut it = a.iter::<Object>();
                    let mut budget = 65536usize;
                    while let Some(Object::Number(n)) = it.next() {
                        let start = n.as_i32() as u16;
                        match it.next() {
                            Some(Object::Array(arr)) => {
                                let mut v = arr.iter::<f32>();
                                let mut code = start;
                                while let (Some(w), Some(x), Some(y)) =
                                    (v.next(), v.next(), v.next())
                                {
                                    vertical_metrics
                                        .insert(code, (w / 1000., x / 1000., y / 1000.));
                                    budget = budget.saturating_sub(1);
                                    if budget == 0 || code == u16::MAX {
                                        break;
                                    }
                                    code += 1;
                                }
                            }
                            Some(Object::Number(end)) => {
                                if let (
                                    Some(Object::Number(w)),
                                    Some(Object::Number(x)),
                                    Some(Object::Number(y)),
                                ) = (it.next(), it.next(), it.next())
                                {
                                    for k in (start..=end.as_i32() as u16).take(budget) {
                                        vertical_metrics.insert(
                                            k,
                                            (
                                                w.as_f32() / 1000.,
                                                x.as_f32() / 1000.,
                                                y.as_f32() / 1000.,
                                            ),
                                        );
                                        budget -= 1;
                                    }
                                }
                            }
                            _ => break,
                        }
                        if budget == 0 {
                            break;
                        }
                    }
                }
            }
            if let Some(a) = desc.get::<Array>(b"W".as_slice()) {
                let mut it = a.iter::<Object>();
                let mut budget = 131072usize;
                while let Some(Object::Number(n)) = it.next() {
                    let start = n.as_i32() as u16;
                    match it.next() {
                        Some(Object::Array(arr)) => {
                            for (j, x) in arr.iter::<f32>().take(budget).enumerate() {
                                widths.insert(start.saturating_add(j as u16), x / 1000.);
                                budget -= 1
                            }
                        }
                        Some(Object::Number(last)) => {
                            if let Some(Object::Number(w)) = it.next() {
                                for k in (start..=last.as_i32() as u16).take(budget) {
                                    widths.insert(k, w.as_f32() / 1000.);
                                    budget -= 1
                                }
                            }
                        }
                        _ => break,
                    }
                    if budget == 0 {
                        issues = true;
                        break;
                    }
                }
            }
        }
        // Unembedded Arial with Identity-H can expose standard TrueType
        // glyph indices instead of Unicode. Require matching ASCII advances
        // and no explicit character mapping before using this fallback.
        if wide
            && base.as_ref().is_some_and(|n| n.as_str() == "Identity-H")
            && !d.contains_key(b"ToUnicode".as_slice())
            && map.is_empty()
            && d.get::<Name>(b"BaseFont".as_slice())
                .is_some_and(|n| matches!(n.as_str(), "Arial" | "Arial,Bold"))
            && d.get::<Array>(b"DescendantFonts".as_slice())
                .and_then(|a| a.iter::<Dict>().next())
                .is_some_and(|desc| {
                    desc.get::<Dict>(b"FontDescriptor".as_slice())
                        .is_some_and(|fd| {
                            !fd.contains_key(b"FontFile2".as_slice())
                                && !fd.contains_key(b"FontFile3".as_slice())
                        })
                        && !desc.contains_key(b"CIDToGIDMap".as_slice())
                })
            && widths.get(&3) == Some(&0.278)
            && (19..=28).all(|k| widths.get(&k) == Some(&0.556))
            && matches!(widths.get(&36), Some(&0.667) | Some(&0.722))
        {
            for code in 3u16..=97 {
                map.insert(code, ((code + 29) as u8 as char).to_string());
            }
            issues = true;
        }
        if gbk {
            cmap(include_bytes!("gb1.txt"), &mut map);
        }
        if let Some(s) = d.get::<Stream>(b"ToUnicode".as_slice()) {
            issues |= s
                .decoded()
                .ok()
                .and_then(|b| cmap_impl(&b, &mut map, true))
                .is_none();
        }
        if wide {
            if let Some(raw) = d
                .get::<Stream>(b"Encoding".as_slice())
                .and_then(|st| st.decoded().ok())
            {
                if let Some(ids) = simple_cids(&raw, false) {
                    widths = ids
                        .into_iter()
                        .map(|(code, cid)| (code, widths.get(&cid).copied().unwrap_or(default)))
                        .collect();
                    wide = false;
                }
            }
        }
        if wide && (map.is_empty() || base.as_ref().map(Name::as_str) != Some("Identity-H")) {
            issues = true
        }
        for (k, v) in map.iter_mut() {
            if wide && matches!(v.as_bytes(), [8..=13]) {
                *v = " ".into()
            }

            if v == "�" {
                issues = true;
                *v = char::from_u32(*k as u32).unwrap_or('�').to_string()
            }
        }
        // All single-byte encodings take the direct-index path, as do low CIDs.
        let low = (0..256u16)
            .map(|k| {
                (
                    map.remove(&k).unwrap_or_else(|| "�".into()),
                    widths.remove(&k).unwrap_or(default),
                )
            })
            .collect();
        Self {
            overhang,
            low,
            wide,
            gbk,
            vertical,
            vertical_default,
            vertical_metrics,
            map,
            widths,
            default,
            issues,
        }
    }
}
#[test]
fn cmap_ranges() {
    let mut m = HashMap::new();
    cmap(b"1 beginbfchar <21> <00660069> endbfchar 2 beginbfrange <30> <32> <0030> <40> <41> [<03b1><03b2>] endbfrange",&mut m).unwrap();
    assert_eq!(m[&33], "fi");
    assert_eq!(m[&50], "2");
    assert_eq!(m[&65], "β");
}
#[test]
fn cmap_empty_destination_and_carry() {
    let mut m = HashMap::new();
    cmap(b"2 beginbfchar <0001> <> <0002> <00660069> endbfchar 1 beginbfrange <0003> <0004> <0041ffff> endbfrange", &mut m).unwrap();
    assert!(!m.contains_key(&1));
    assert_eq!(m[&2], "fi");
    assert_eq!(m[&3], "A\u{ffff}");
    assert_eq!(m[&4], "B\0");
}

fn simple_cids(bytes: &[u8], mixed: bool) -> Option<HashMap<u16, u16>> {
    let arena = Bump::new();
    let mut l = Lexer {
        data: bytes,
        arena: &arena,
    };
    let mut ids = HashMap::new();
    let mut valid = false;
    let mut budget = 131072usize;
    while let Some(t) = l.next().ok()? {
        let range = match t {
            T::Op(b"begincodespacerange") => {
                while let Some(T::Str(a)) = l.next().ok()? {
                    let T::Str(b) = l.next().ok()?? else {
                        return None;
                    };
                    if !mixed && (a.len() != 1 || b.len() != 1) {
                        return None;
                    }
                    valid = true;
                }
                continue;
            }
            T::Op(b"begincidrange") => true,
            T::Op(b"begincidchar") => false,
            _ => continue,
        };
        while let Some(T::Str(a)) = l.next().ok()? {
            let start = id(a)?;
            let end = if range {
                let T::Str(b) = l.next().ok()?? else {
                    return None;
                };
                id(b)?
            } else {
                start
            };
            let cid = l.next().ok()??.num()? as u16;
            if end < start || (!mixed && end > 255) {
                return None;
            }
            budget = budget.checked_sub(end as usize - start as usize + 1)?;
            for k in start..=end {
                ids.insert(k, cid.checked_add(k - start)?);
            }
        }
    }
    (valid && !ids.is_empty()).then_some(ids)
}

pub fn gbk_cids(data: &[u8]) -> Vec<u8> {
    static IDS: LazyLock<HashMap<u16, u16>> =
        LazyLock::new(|| simple_cids(include_bytes!("gbk.txt"), true).unwrap_or_default());
    let mut out = Vec::with_capacity(data.len() * 2);
    let mut it = data.iter();
    while let Some(&a) = it.next() {
        let code = if (0x81..=0xfe).contains(&a) {
            u16::from_be_bytes([a, it.next().copied().unwrap_or(0)])
        } else {
            a as u16
        };
        out.extend_from_slice(&IDS.get(&code).copied().unwrap_or(0).to_be_bytes());
    }
    out
}
#[test]
fn glyph_code_lengths() {
    assert_eq!(glyph("check"), "✓");
    assert_eq!(glyph("notsatisfies"), "⊭");
    assert_eq!(glyph("union"), "∪");
    assert_eq!(glyph("universal"), "∀");
    assert_eq!(glyph("uni0041"), "A");
    assert_eq!(glyph("uni00000004"), "�");
}
#[test]
fn cid_decoding() {
    let ids=simple_cids(b"1 begincodespacerange <20> <7f> endcodespacerange 1 begincidrange <20> <24> 6 endcidrange",false).unwrap();
    assert_eq!(ids[&0x24], 10);
    assert_eq!(gbk_cids(b"\xd2\xbb").len(), 2);
}
