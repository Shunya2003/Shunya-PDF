use hayro_syntax::{
    object::{Array, Dict, Object, String as PdfString},
    Pdf,
};
use std::collections::HashMap;
pub fn decode(data: &[u8]) -> String {
    if let Some(bytes) = data.strip_prefix(&[254, 255]) {
        super::font::utf(bytes)
    } else {
        if let Some(text) = data.strip_prefix(&[239, 187, 191]) {
            return String::from_utf8_lossy(text).into_owned();
        }
        data.iter()
            .copied()
            .take_while(|&b| b != 0)
            .map(|b| match b {
                24..=31 => "˘ˇˆ˙˝˛˚˜".chars().nth((b - 24) as usize).unwrap(),
                128..=158 => "•†‡…—–ƒ⁄‹›−‰„“”‘’‚™ﬁﬂŁŒŠŸŽıłœšž"
                    .chars()
                    .nth((b - 128) as usize)
                    .unwrap_or('�'),
                160 => '€',
                _ => b as char,
            })
            .collect()
    }
}
pub fn parent_tree(pdf: &Pdf) -> Option<Dict<'_>> {
    if !pdf
        .pages()
        .iter()
        .any(|p| p.raw().contains_key(b"StructParents".as_slice()))
    {
        return None;
    }
    let data = pdf.data().as_ref().as_ref();
    // Read a trailer root reference, checking the resolved catalog before using it.
    let finder = memchr::memmem::FinderRev::new(b"/Root");
    for offset in finder.rfind_iter(data).take(32) {
        let mut tokens = data[offset + 5..]
            .split(|c| c.is_ascii_whitespace())
            .filter(|p| !p.is_empty());
        let mut num = || {
            std::str::from_utf8(tokens.next()?)
                .ok()?
                .parse::<i32>()
                .ok()
        };
        let (Some(n), Some(g)) = (num(), num()) else {
            continue;
        };
        let id = hayro_syntax::object::ObjRef::new(n, g);
        if let Some(catalog) = pdf.xref().get::<Dict>(id.into()) {
            if let Some(root) = catalog.get::<Dict>(b"StructTreeRoot".as_slice()) {
                if may_replace(pdf, data) == Some(false) {
                    return None;
                }
                return root.get::<Dict>(b"ParentTree".as_slice());
            }
            if catalog
                .get::<hayro_syntax::object::Name>(b"Type".as_slice())
                .is_some_and(|n| n.as_str() == "Catalog")
            {
                return None;
            }
        }
    }
    None
}
fn parents<'a>(d: &Dict<'a>, target: i32, depth: u8, budget: &mut usize) -> Option<Array<'a>> {
    if depth > 24 || *budget == 0 {
        return None;
    }
    *budget -= 1;
    if let Some(limits) = d.get::<Array>(b"Limits".as_slice()) {
        let mut nums = limits.iter::<f32>();
        if (target as f32) < nums.next()? || (target as f32) > nums.next()? {
            return None;
        }
    }
    if let Some(nums) = d.get::<Array>(b"Nums".as_slice()) {
        let mut iter = nums.flex_iter();
        while let Some(i) = iter.next::<f32>() {
            let o = iter.next::<Object>()?;
            if i as i32 == target {
                if let Object::Array(a) = o {
                    return Some(a);
                }
                return None;
            }
        }
    }
    if let Some(kids) = d.get::<Array>(b"Kids".as_slice()) {
        for kid in kids.iter::<Dict>() {
            if let Some(v) = parents(&kid, target, depth + 1, budget) {
                return Some(v);
            }
        }
    }
    None
}
pub fn replacements(d: &Dict, tree: Option<&Dict>) -> HashMap<i32, String> {
    let mut result = HashMap::new();
    if let (Some(t), Some(idx)) = (tree, d.get::<f32>(b"StructParents".as_slice())) {
        if let Some(a) = parents(t, idx as i32, 0, &mut 10000) {
            for (i, obj) in a.iter::<Object>().enumerate() {
                if let Object::Dict(e) = obj {
                    if let Some(v) = e.get::<PdfString>(b"ActualText".as_slice()) {
                        // A compacted/broken ParentTree can omit unused entries. When
                        // the StructElem explicitly names one MCID, use that ID.
                        let explicit = e.get::<f32>(b"K".as_slice()).or_else(|| {
                            let arr = e.get::<Array>(b"K".as_slice())?;
                            let mut raw = arr.raw_iter();
                            let first = raw.next()?;
                            if raw.next().is_some() {
                                return None;
                            }
                            if let hayro_syntax::object::MaybeRef::NotRef(Object::Number(n)) = first
                            {
                                Some(n.as_f32())
                            } else {
                                None
                            }
                        });
                        let key = explicit
                            .filter(|v| v.is_finite() && *v >= 0. && v.fract() == 0.)
                            .map_or(i as i32, |v| v as i32);
                        result.insert(key, decode(&v.get()));
                    }
                }
            }
        }
    }
    result
}

// Skip resolving thousands of structure objects when no replacement key
// exists. Inspect compressed object dictionaries too. On ambiguity walk the tree.
fn may_replace(pdf: &Pdf, data: &[u8]) -> Option<bool> {
    use hayro_syntax::object::{ObjRef, Stream};
    let has = |d: &[u8]| {
        memchr::memmem::find(d, b"/ActualText").is_some()
            || memchr::memmem::find(d, b"/#41").is_some()
            || memchr::memmem::find(d, b"/A#").is_some()
    };
    if has(data) {
        return Some(true);
    }
    for (count, i) in memchr::memmem::find_iter(data, b"/ObjStm").enumerate() {
        if count >= 256 {
            return None;
        }
        let header = &data[i.saturating_sub(512)..i];
        let end = memchr::memmem::rfind(header, b"obj")?;
        let mut parts = header[..end]
            .rsplit(|b| b.is_ascii_whitespace())
            .filter(|s| !s.is_empty());
        let mut number = || std::str::from_utf8(parts.next()?).ok()?.parse::<i32>().ok();
        let g = number()?;
        let id = ObjRef::new(number()?, g);
        let stream = pdf.xref().get::<Stream>(id.into())?;
        if has(&stream.decoded().ok()?) {
            return Some(true);
        }
    }
    Some(false)
}
#[test]
fn pdf_doc_string() {
    assert_eq!(decode(&[128, 0]), "•");
    assert_eq!(decode(&[254, 255, 0, 65]), "A");
}
