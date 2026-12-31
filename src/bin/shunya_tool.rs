//! Standalone editing toolkit. No editing graph allocation in the extraction binary.
use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{
    decode_text_string, dictionary, text_string, Dictionary, Document, EncryptionState,
    EncryptionVersion, Object, ObjectId, Permissions, Stream,
};
use rand::RngCore;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs::{self, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Arc;
type R<T> = Result<T, Box<dyn Error>>;
fn err<T>(s: impl Into<String>) -> R<T> {
    Err(s.into().into())
}
fn map_input(p: &str) -> R<lopdf::SharedBytes> {
    if fs::metadata(p)?.len() > 512 * 1024 * 1024 {
        return err("toolkit input size limit (512 MiB)");
    }
    if std::env::var_os("SHUNYA_SAFE_READ").is_some() {
        Ok(Arc::new(fs::read(p)?))
    } else {
        let f = fs::File::open(p)?;
        // SAFETY: CLI inputs must remain immutable during the command.
        let mmap = unsafe { memmap2::Mmap::map(&f)? };
        Ok(Arc::new(mmap))
    }
}
fn load(p: &str) -> R<Document> {
    load_mode(p, false)
}
fn load_mode(p: &str, page_edit: bool) -> R<Document> {
    parse_input(map_input(p)?, page_edit)
}
fn parse_input(data: lopdf::SharedBytes, page_edit: bool) -> R<Document> {
    let pw = std::env::var("SHUNYA_PDF_PASSWORD").unwrap_or_default();
    let mut d = if page_edit {
        Document::load_for_page_edit(data, &pw)?
    } else {
        Document::load_mem_with_password((*data).as_ref(), &pw)?
    };
    // The reader already decrypted authenticated objects. Remove the encryption
    // dictionary, never decrypt the same bytes twice.
    if d.is_encrypted() {
        if d.encryption_state.is_none() {
            return err("password required or invalid");
        }
        if let Some(id) = d
            .trailer
            .remove(b"Encrypt")
            .and_then(|x| x.as_reference().ok())
        {
            d.objects.remove(&id);
        }
    }
    if d.objects.len() > 1_000_000 {
        return err("toolkit object count limit (1,000,000)");
    }
    if d.page_iter().next().is_none() {
        return err("no readable pages");
    }
    Ok(d)
}
fn signed(d: &Document) -> bool {
    d.objects.values().any(|o| {
        o.as_dict().is_ok_and(|x| {
            x.has_type(b"Sig")
                || (x.get(b"FT").and_then(Object::as_name).ok() == Some(b"Sig") && x.has(b"V"))
        })
    })
}
fn validate_tree(d: &Document) -> R<()> {
    let root = d.catalog()?.get(b"Pages")?.as_reference()?;
    let n = d.get_dictionary(root)?.get(b"Count")?.as_i64()?;
    let ids = pages(d);
    if n <= 0
        || n as usize != ids.len()
        || ids.iter().copied().collect::<BTreeSet<_>>().len() != ids.len()
    {
        return err("incomplete or duplicate page tree");
    }
    // Verify that references reachable from the catalog/Info exist. Reject
    // malformed graph edits instead of silently dropping unresolved data.
    let mut todo = vec![d.trailer.get(b"Root")?];
    if let Ok(v) = d.trailer.get(b"Info") {
        todo.push(v)
    }
    let mut seen = std::collections::HashSet::with_capacity(d.objects.len());
    let mut work = 0usize;
    while let Some(o) = todo.pop() {
        work += 1;
        if work > 5_000_000 {
            return err("object graph work limit");
        }
        match o {
            Object::Reference(id) => {
                if seen.insert(*id) {
                    todo.push(
                        d.objects
                            .get(id)
                            .ok_or("unresolved object in document graph")?,
                    )
                }
            }
            Object::Array(a) => todo.extend(a.iter()),
            Object::Dictionary(a) => todo.extend(a.iter().map(|(_, v)| v)),
            Object::Stream(a) => todo.extend(a.dict.iter().map(|(_, v)| v)),
            _ => {}
        }
    }
    Ok(())
}
fn editable(d: &Document) -> R<()> {
    validate_tree(d)?;
    if signed(d) {
        return err("signed PDF: editing would invalidate its signature; use an unsigned copy");
    }
    if d.encryption_state.is_some() {
        return err("encrypted input: explicitly decrypt to a new file before editing");
    }
    Ok(())
}
fn check_plain(d: &Document) -> R<()> {
    editable(d)?;
    if d.catalog()?.has(b"AcroForm") {
        return err("page selection/merge of interactive forms is not supported; flatten first");
    }
    Ok(())
}
fn clean_trailer(d: &mut Document) {
    for k in [
        b"Prev".as_slice(),
        b"XRefStm",
        b"Type",
        b"W",
        b"Index",
        b"Length",
        b"Filter",
        b"DecodeParms",
    ] {
        d.trailer.remove(k);
    }
}
fn save(d: &mut Document, p: &str) -> R<()> {
    clean_trailer(d);
    publish(p, |f| {
        d.save_to(f)?;
        Ok(())
    })
}
fn publish(p: &str, write: impl FnOnce(&mut BufWriter<fs::File>) -> R<()>) -> R<()> {
    // Publish a complete new file, never overwrite an input or an existing output.
    let target = Path::new(p);
    if target.exists() {
        return err("output already exists");
    }
    let folder = target
        .parent()
        .filter(|x| !x.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let tmp = folder.join(format!(
        ".shunya-{}-{:016x}.tmp",
        std::process::id(),
        rand::random::<u64>()
    ));
    let result = (|| -> R<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut f = BufWriter::with_capacity(128 * 1024, options.open(&tmp)?);
        write(&mut f)?;
        f.flush()?;
        f.get_ref().sync_all()?;
        drop(f);
        fs::hard_link(&tmp, target)?;
        Ok(())
    })();
    let _ = fs::remove_file(&tmp);
    result
}
fn q(s: &str) -> String {
    let mut x = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => x.push_str("\\\""),
            '\\' => x.push_str("\\\\"),
            '\n' => x.push_str("\\n"),
            '\r' => x.push_str("\\r"),
            '\t' => x.push_str("\\t"),
            c if c < ' ' => x.push_str(&format!("\\u{:04x}", c as u32)),
            c => x.push(c),
        }
    }
    x.push('"');
    x
}
fn obj_text(o: &Object) -> String {
    decode_text_string(o).unwrap_or_else(|_| match o {
        Object::Name(n) => String::from_utf8_lossy(n).into_owned(),
        _ => String::new(),
    })
}
fn deref<'a>(d: &'a Document, o: &'a Object) -> R<&'a Object> {
    Ok(d.dereference(o)?.1)
}
fn dict<'a>(d: &'a Document, o: &'a Object) -> R<&'a Dictionary> {
    Ok(deref(d, o)?.as_dict()?)
}
fn pages(d: &Document) -> Vec<ObjectId> {
    d.page_iter().collect()
}
fn select(spec: &str, n: usize) -> R<Vec<usize>> {
    if spec == "all" {
        return Ok((1..=n).collect());
    }
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let number = |s: &str| -> R<usize> {
        let i = if s == "end" || s == "z" {
            n
        } else {
            s.parse()?
        };
        if i < 1 || i > n {
            return err("page number out of range");
        }
        Ok(i)
    };
    for part in spec.split(',') {
        let (a, b) = if let Some((a, b)) = part.split_once('-') {
            (number(a)?, number(b)?)
        } else {
            let a = number(part)?;
            (a, a)
        };
        let iter: Box<dyn Iterator<Item = usize>> = if a <= b {
            Box::new(a..=b)
        } else {
            Box::new((b..=a).rev())
        };
        for i in iter {
            if !seen.insert(i) {
                return err("duplicate page selection not supported");
            }
            out.push(i);
        }
    }
    if out.is_empty() {
        return err("empty page selection");
    }
    Ok(out)
}
fn inherited(d: &Document, id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut id = id;
    let mut seen = BTreeSet::new();
    for _ in 0..64 {
        if !seen.insert(id) {
            return None;
        }
        let p = d.get_dictionary(id).ok()?;
        if let Ok(v) = p.get(key) {
            return Some(v.clone());
        }
        id = p.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}
fn materialize(d: &mut Document, ids: &[ObjectId]) -> R<()> {
    for &id in ids {
        let attrs: Vec<_> = [b"Resources".as_slice(), b"MediaBox", b"CropBox", b"Rotate"]
            .iter()
            .filter_map(|k| inherited(d, id, k).map(|o| (*k, o)))
            .collect();
        let p = d.get_dictionary_mut(id)?;
        for (k, v) in attrs {
            p.set(k, v)
        }
        if !p.has(b"MediaBox") {
            return err("page missing inherited MediaBox");
        }
    }
    Ok(())
}
fn new_tree(d: &mut Document, ids: &[ObjectId]) -> R<ObjectId> {
    let id=d.add_object(dictionary!{"Type"=>"Pages","Count"=>ids.len() as i64,"Kids"=>ids.iter().copied().map(Object::Reference).collect::<Vec<_>>()});
    for &p in ids {
        d.get_dictionary_mut(p)?.set("Parent", id);
    }
    Ok(id)
}
fn named_key(o: &Object) -> Option<Vec<u8>> {
    match o {
        Object::Name(v) | Object::String(v, _) => Some(v.clone()),
        _ => None,
    }
}
fn named_destinations(d: &Document) -> R<BTreeMap<Vec<u8>, Object>> {
    let mut map = BTreeMap::new();
    if let Ok(o) = d.catalog()?.get(b"Dests") {
        for (k, v) in dict(d, o)?.iter() {
            map.insert(k.clone(), v.clone());
        }
    }
    if let Some(root) = d
        .catalog()?
        .get(b"Names")
        .ok()
        .and_then(|v| dict(d, v).ok())
        .and_then(|v| v.get(b"Dests").ok())
    {
        let mut todo = vec![root];
        let mut seen = BTreeSet::new();
        let mut count = 0;
        while let Some(o) = todo.pop() {
            count += 1;
            if count > 100000 {
                return err("name tree limit");
            }
            if let Ok(id) = o.as_reference() {
                if !seen.insert(id) {
                    return err("cyclic name tree");
                }
            }
            let node = dict(d, o)?;
            if let Ok(v) = node.get(b"Kids") {
                todo.extend(deref(d, v)?.as_array()?.iter())
            }
            if let Ok(v) = node.get(b"Names") {
                let a = deref(d, v)?.as_array()?;
                if a.len() % 2 != 0 {
                    return err("invalid name tree");
                };
                for pair in a.chunks_exact(2) {
                    if let Some(k) = named_key(&pair[0]) {
                        map.insert(k, pair[1].clone());
                    }
                }
            }
        }
    }
    Ok(map)
}
fn direct_dest(d: &Document, o: &Object, names: &BTreeMap<Vec<u8>, Object>) -> Option<Object> {
    let mut o = deref(d, o).ok()?;
    if let Some(k) = named_key(o) {
        o = deref(d, names.get(&k)?).ok()?;
    }
    if let Ok(a) = o.as_dict() {
        o = deref(d, a.get(b"D").ok()?).ok()?;
    }
    let a = o.as_array().ok()?;
    a.first()?.as_reference().ok()?;
    Some(o.clone())
}
fn target_id(o: &Object) -> Option<ObjectId> {
    o.as_array().ok()?.first()?.as_reference().ok()
}
#[derive(Clone)]
struct Outline {
    data: Dictionary,
    children: Vec<Outline>,
    closed: bool,
}
fn collect_outlines(
    d: &Document,
    names: &BTreeMap<Vec<u8>, Object>,
    keep: &BTreeSet<ObjectId>,
) -> R<Vec<Outline>> {
    fn walk(
        d: &Document,
        names: &BTreeMap<Vec<u8>, Object>,
        keep: &BTreeSet<ObjectId>,
        mut next: Option<ObjectId>,
        seen: &mut BTreeSet<ObjectId>,
        depth: usize,
    ) -> R<Vec<Outline>> {
        if depth > 64 {
            return err("outline nesting limit");
        }
        let mut out = Vec::new();
        while let Some(id) = next {
            if !seen.insert(id) || seen.len() > 100000 {
                return err("cyclic or oversized outline");
            }
            let src = d.get_dictionary(id)?;
            next = src.get(b"Next").and_then(Object::as_reference).ok();
            let children = walk(
                d,
                names,
                keep,
                src.get(b"First").and_then(Object::as_reference).ok(),
                seen,
                depth + 1,
            )?;
            let mut data = src.clone();
            for k in [
                b"Parent".as_slice(),
                b"Prev",
                b"Next",
                b"First",
                b"Last",
                b"Count",
            ] {
                data.remove(k);
            }
            let dest = src.get(b"Dest").ok().or_else(|| {
                src.get(b"A")
                    .ok()
                    .and_then(|o| dict(d, o).ok())
                    .filter(|a| a.get(b"S").and_then(Object::as_name).ok() == Some(b"GoTo"))
                    .and_then(|a| a.get(b"D").ok())
            });
            if let Some(dest) = dest {
                if let Some(v) = direct_dest(d, dest, names)
                    .filter(|x| target_id(x).is_some_and(|id| keep.contains(&id)))
                {
                    data.remove(b"A");
                    data.set("Dest", v);
                } else {
                    data.remove(b"Dest");
                    data.remove(b"A");
                    if children.is_empty() {
                        continue;
                    }
                }
            }
            out.push(Outline {
                data,
                children,
                closed: src.get(b"Count").and_then(Object::as_i64).unwrap_or(0) < 0,
            });
        }
        Ok(out)
    }
    let first = d
        .catalog()?
        .get(b"Outlines")
        .ok()
        .and_then(|v| dict(d, v).ok())
        .and_then(|v| v.get(b"First").and_then(Object::as_reference).ok());
    walk(d, names, keep, first, &mut BTreeSet::new(), 0)
}
fn install_outlines(d: &mut Document, tree: &[Outline]) -> R<()> {
    fn write(d: &mut Document, nodes: &[Outline], parent: ObjectId) -> R<i64> {
        let ids: Vec<_> = nodes.iter().map(|n| d.add_object(n.data.clone())).collect();
        let mut visible = 0;
        for (i, n) in nodes.iter().enumerate() {
            let id = ids[i];
            let children = write(d, &n.children, id)?;
            let a = d.get_dictionary_mut(id)?;
            a.set("Parent", parent);
            if i > 0 {
                a.set("Prev", ids[i - 1]);
            }
            if i + 1 < ids.len() {
                a.set("Next", ids[i + 1]);
            }
            if children > 0 {
                a.set("Count", if n.closed { -children } else { children });
            }
            visible += 1 + if n.closed { 0 } else { children };
        }
        if let (Some(first), Some(last)) = (ids.first(), ids.last()) {
            let p = d.get_dictionary_mut(parent)?;
            p.set("First", *first);
            p.set("Last", *last);
        }
        Ok(visible)
    }
    if tree.is_empty() {
        d.catalog_mut()?.remove(b"Outlines");
        return Ok(());
    }
    let root = d.add_object(dictionary! {"Type"=>"Outlines"});
    let n = write(d, tree, root)?;
    d.get_dictionary_mut(root)?.set("Count", n);
    d.catalog_mut()?.set("Outlines", root);
    Ok(())
}
fn rewrite_links(
    d: &mut Document,
    ids: &[ObjectId],
    names: &BTreeMap<Vec<u8>, Object>,
    keep: &BTreeSet<ObjectId>,
) -> R<()> {
    for &p in ids {
        let refs = d
            .get_dictionary(p)?
            .get(b"Annots")
            .ok()
            .and_then(|o| deref(d, o).ok())
            .and_then(|o| o.as_array().ok())
            .cloned()
            .unwrap_or_default();
        let mut good = Vec::new();
        for a in refs {
            let Ok(src) = dict(d, &a) else { continue };
            if src.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Link") {
                good.push(a);
                continue;
            }
            let dest = src.get(b"Dest").ok().or_else(|| {
                src.get(b"A")
                    .ok()
                    .and_then(|o| dict(d, o).ok())
                    .filter(|a| a.get(b"S").and_then(Object::as_name).ok() == Some(b"GoTo"))
                    .and_then(|a| a.get(b"D").ok())
            });
            if let Some(dest) = dest {
                if let Some(v) = direct_dest(d, dest, names)
                    .filter(|x| target_id(x).is_some_and(|id| keep.contains(&id)))
                {
                    let mut dst = src.clone();
                    dst.remove(b"A");
                    dst.set("Dest", v);
                    good.push(if let Ok(id) = a.as_reference() {
                        *d.get_dictionary_mut(id)? = dst;
                        Object::Reference(id)
                    } else {
                        Object::Dictionary(dst)
                    });
                }
            } else {
                good.push(a)
            }
        }
        if d.get_dictionary(p)?.has(b"Annots") {
            d.get_dictionary_mut(p)?.set("Annots", good);
        }
    }
    Ok(())
}
fn page_labels(d: &Document, n: usize) -> R<Option<Vec<String>>> {
    let Ok(root) = d.catalog()?.get(b"PageLabels") else {
        return Ok(None);
    };
    let mut todo = vec![root];
    let mut seen = BTreeSet::new();
    let mut rules = BTreeMap::new();
    let mut work = 0;
    while let Some(o) = todo.pop() {
        work += 1;
        if work > 100000 {
            return err("page label tree limit");
        }
        if let Ok(id) = o.as_reference() {
            if !seen.insert(id) {
                return err("cyclic page label tree");
            }
        }
        let a = dict(d, o)?;
        if let Ok(k) = a.get(b"Kids") {
            todo.extend(deref(d, k)?.as_array()?.iter());
        }
        if let Ok(nums) = a.get(b"Nums") {
            let nums = deref(d, nums)?.as_array()?;
            if nums.len() % 2 != 0 {
                return err("bad PageLabels tree");
            }
            for pair in nums.chunks_exact(2) {
                let i = pair[0].as_i64()?;
                if i < 0 || i as usize >= n {
                    return err("invalid page label index");
                }
                if rules
                    .insert(i as usize, dict(d, &pair[1])?.clone())
                    .is_some()
                {
                    return err("duplicate page label index");
                }
            }
        }
    }
    fn roman(mut n: usize) -> R<String> {
        if n > 39999 {
            return err("roman page label limit");
        }
        let mut s = String::new();
        for (v, t) in [
            (1000, "M"),
            (900, "CM"),
            (500, "D"),
            (400, "CD"),
            (100, "C"),
            (90, "XC"),
            (50, "L"),
            (40, "XL"),
            (10, "X"),
            (9, "IX"),
            (5, "V"),
            (4, "IV"),
            (1, "I"),
        ] {
            while n >= v {
                n -= v;
                s.push_str(t)
            }
        }
        Ok(s)
    }
    let mut labels = Vec::with_capacity(n);
    for i in 0..n {
        let Some((&idx, a)) = rules.range(..=i).next_back() else {
            labels.push((i + 1).to_string());
            continue;
        };
        let mut label = a.get(b"P").map(obj_text).unwrap_or_default();
        let start = a.get(b"St").and_then(Object::as_i64).unwrap_or(1);
        if start < 1 || start > 1_000_000 {
            return err("invalid page label start");
        }
        let k = start as usize + i - idx;
        let suffix = match a.get(b"S").and_then(Object::as_name).ok() {
            None => String::new(),
            Some(b"D") => k.to_string(),
            Some(b"R") => roman(k)?,
            Some(b"r") => roman(k)?.to_lowercase(),
            Some(b"A") | Some(b"a") => {
                if k > 26000 {
                    return err("alphabetic page label limit");
                }
                let base = if a.get(b"S").and_then(Object::as_name).ok() == Some(b"A") {
                    b'A'
                } else {
                    b'a'
                };
                ((base + ((k - 1) % 26) as u8) as char)
                    .to_string()
                    .repeat((k - 1) / 26 + 1)
            }
            _ => return err("unknown page label style"),
        };
        label.push_str(&suffix);
        labels.push(label)
    }
    Ok(Some(labels))
}
fn install_labels(d: &mut Document, labels: &[String]) -> R<()> {
    let mut nums = Vec::with_capacity(labels.len() * 2);
    for (i, v) in labels.iter().enumerate() {
        if i > 0 && v == &labels[i - 1] {
            continue;
        }
        nums.push(Object::Integer(i as i64));
        nums.push(Object::Dictionary(dictionary! {"P"=>text_string(v)}));
    }
    d.catalog_mut()?
        .set("PageLabels", dictionary! {"Nums"=>nums});
    Ok(())
}
fn reorder(d: &mut Document, indices: &[usize]) -> R<()> {
    let all = pages(d);
    if indices.len() != all.len() {
        check_plain(d)?;
    }
    reorder_validated(d, indices, &all)
}
fn reorder_validated(d: &mut Document, indices: &[usize], all: &[ObjectId]) -> R<()> {
    let ids: Vec<_> = indices.iter().map(|i| all[*i - 1]).collect();
    let changed = ids != all;
    if changed {
        let labels = page_labels(d, all.len())?;
        let names = named_destinations(d)?;
        let keep: BTreeSet<_> = ids.iter().copied().collect();
        let outlines = collect_outlines(d, &names, &keep)?;
        rewrite_links(d, &ids, &names, &keep)?;
        install_outlines(d, &outlines)?;
        // Retain unrelated name trees (e.g. embedded files); destinations
        // have been normalized into direct page references.
        let mut others = d
            .catalog()?
            .get(b"Names")
            .ok()
            .and_then(|o| dict(d, o).ok())
            .cloned()
            .unwrap_or_default();
        others.remove(b"Dests");
        let c = d.catalog_mut()?;
        for k in [
            b"Dests".as_slice(),
            b"PageLabels",
            b"StructTreeRoot",
            b"MarkInfo",
            b"OpenAction",
            b"Threads",
            b"Names",
        ] {
            c.remove(k);
        }
        if !others.is_empty() {
            c.set("Names", others);
        }
        if let Some(labels) = labels {
            install_labels(
                d,
                &indices
                    .iter()
                    .map(|i| labels[*i - 1].clone())
                    .collect::<Vec<_>>(),
            )?;
        }
        eprintln!(
            "note: surviving bookmarks, page labels and local links retained; tags not remapped"
        );
    }
    materialize(d, &ids)?;
    let tree = new_tree(d, &ids)?;
    d.catalog_mut()?.set("Pages", tree);
    if changed {
        d.prune_objects();
    }
    Ok(())
}
// Project only the selected page subgraph for a split chunk, preserving
// surviving bookmarks, page labels, non-destination name trees, and local links
// without cloning the full document. Falls back to `None` only if an unexpected
// cross-page reference is encountered.
fn split_subset(
    d: &Document,
    ids: &[ObjectId],
    indices: &[usize],
    labels: Option<&[String]>,
    names: &BTreeMap<Vec<u8>, Object>,
) -> R<Option<Document>> {
    let src_catalog = d.catalog()?;
    let mut out = Document::with_version(&d.version);
    out.max_id = d.max_id;
    out.binary_mark = d.binary_mark.clone();
    out.trailer = d.trailer.clone();
    let root = d.trailer.get(b"Root")?.as_reference()?;

    let mut catalog = src_catalog.clone();
    let mut others = src_catalog
        .get(b"Names")
        .ok()
        .and_then(|o| dict(d, o).ok())
        .cloned()
        .unwrap_or_default();
    others.remove(b"Dests");
    for k in [
        b"Dests".as_slice(),
        b"PageLabels",
        b"StructTreeRoot",
        b"MarkInfo",
        b"OpenAction",
        b"Threads",
        b"Names",
        b"Outlines",
    ] {
        catalog.remove(k);
    }
    if !others.is_empty() {
        catalog.set("Names", others);
    }
    out.objects.insert(root, Object::Dictionary(catalog));

    let keep_btree: BTreeSet<_> = ids.iter().copied().collect();
    let keep: std::collections::HashSet<_> = ids.iter().copied().collect();

    for &id in ids {
        let mut page = d.get_dictionary(id)?.clone();
        for k in [b"Resources".as_slice(), b"MediaBox", b"CropBox", b"Rotate"] {
            if let Some(v) = inherited(d, id, k) {
                page.set(k, v);
            }
        }
        if !page.has(b"MediaBox") {
            return err("missing MediaBox");
        }
        if let Ok(annots) = page.get(b"Annots") {
            let refs = deref(d, annots)?.as_array()?;
            let mut retained = Vec::with_capacity(refs.len());
            for a in refs {
                let Ok(src) = dict(d, a) else {
                    continue;
                };
                if src.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Link") {
                    let local = src.get(b"Dest").ok().or_else(|| {
                        src.get(b"A")
                            .ok()
                            .and_then(|o| dict(d, o).ok())
                            .filter(|action| {
                                action.get(b"S").and_then(Object::as_name).ok() == Some(b"GoTo")
                            })
                            .and_then(|action| action.get(b"D").ok())
                    });
                    if let Some(dest) = local {
                        if let Some(v) = direct_dest(d, dest, names)
                            .filter(|x| target_id(x).is_some_and(|t| keep.contains(&t)))
                        {
                            let mut dst = src.clone();
                            dst.remove(b"A");
                            dst.set("Dest", v);
                            if let Ok(annot_id) = a.as_reference() {
                                out.objects.insert(annot_id, Object::Dictionary(dst));
                                retained.push(Object::Reference(annot_id));
                            } else {
                                retained.push(Object::Dictionary(dst));
                            }
                        }
                        continue;
                    }
                }
                retained.push(a.clone());
            }
            page.set("Annots", retained);
        }
        out.objects.insert(id, Object::Dictionary(page));
    }

    let tree = new_tree(&mut out, ids)?;
    out.catalog_mut()?.set("Pages", tree);

    let outlines = collect_outlines(d, names, &keep_btree)?;
    install_outlines(&mut out, &outlines)?;
    if let Some(labels) = labels {
        let sliced: Vec<String> = indices.iter().map(|i| labels[*i - 1].clone()).collect();
        install_labels(&mut out, &sliced)?;
    }

    fn refs<'a>(root_obj: &'a Object, out: &mut Vec<ObjectId>) {
        let mut stack = vec![root_obj];
        let mut work = 0usize;
        while let Some(o) = stack.pop() {
            work += 1;
            if work > 5_000_000 {
                break;
            }
            match o {
                Object::Reference(id) => out.push(*id),
                Object::Array(a) => stack.extend(a.iter()),
                Object::Dictionary(a) => stack.extend(a.iter().map(|(_, v)| v)),
                Object::Stream(a) => stack.extend(a.dict.iter().map(|(_, v)| v)),
                _ => {}
            }
        }
    }
    let mut todo = Vec::new();
    for (_, v) in out.trailer.iter() {
        refs(v, &mut todo);
    }
    for v in out.objects.values() {
        refs(v, &mut todo);
    }
    let mut seen = std::collections::HashSet::with_capacity(out.objects.len() * 2);
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        if seen.len() > 1_000_000 {
            return err("subset object limit");
        }
        if let Some(o) = out.objects.get(&id) {
            refs(o, &mut todo);
            continue;
        }
        let Some(o) = d.objects.get(&id) else {
            return Ok(None);
        };
        if o.as_dict()
            .is_ok_and(|a| a.has_type(b"Page") || a.has_type(b"Pages") || a.has_type(b"Catalog"))
        {
            return Ok(None);
        }
        refs(o, &mut todo);
        out.objects.insert(id, o.clone());
    }
    Ok(Some(out))
}
// Collect after renumbering so file specifications keep their embedded streams.
// Name-tree keys are distinct from the file specification's original filename.
#[derive(Default)]
struct Attachments {
    entries: BTreeMap<Vec<u8>, (Object, Object)>,
    labels: BTreeSet<String>,
    next: BTreeMap<String, usize>,
}
impl Attachments {
    fn collect(&mut self, d: &Document) -> R<()> {
        let Ok(names) = d.catalog()?.get(b"Names") else {
            return Ok(());
        };
        let Ok(root) = dict(d, names)?.get(b"EmbeddedFiles") else {
            return Ok(());
        };
        let mut todo = vec![root];
        let mut seen = BTreeSet::new();
        let mut nodes = 0;
        while let Some(o) = todo.pop() {
            nodes += 1;
            if nodes > 100000 {
                return err("attachment tree limit");
            }
            if let Ok(id) = o.as_reference() {
                if !seen.insert(id) {
                    return err("cyclic attachment tree");
                }
            }
            let node = dict(d, o)?;
            if let Ok(kids) = node.get(b"Kids") {
                todo.extend(deref(d, kids)?.as_array()?.iter().rev());
            }
            if let Ok(values) = node.get(b"Names") {
                let a = deref(d, values)?.as_array()?;
                if a.len() % 2 != 0 {
                    return err("odd attachment key/value count");
                }
                for pair in a.chunks_exact(2) {
                    let key = deref(d, &pair[0])?;
                    let base = decode_text_string(key)?;
                    let spec = &pair[1];
                    dict(d, spec)?;
                    let mut label = base.clone();
                    let mut name = key.clone();
                    while self.labels.contains(&label) || self.entries.contains_key(name.as_str()?)
                    {
                        let i = self.next.entry(base.clone()).or_insert(2);
                        label = format!("{base} ({i})");
                        *i += 1;
                        name = text_string(&label);
                    }
                    self.labels.insert(label);
                    self.entries
                        .insert(name.as_str()?.to_vec(), (name, spec.clone()));
                }
            }
        }
        Ok(())
    }
    fn install(self, catalog: &mut Dictionary) {
        if self.entries.is_empty() {
            return;
        }
        let mut pairs = Vec::with_capacity(self.entries.len() * 2);
        for (key, spec) in self.entries.into_values() {
            pairs.extend([key, spec]);
        }
        catalog.set(
            "Names",
            dictionary! {"EmbeddedFiles"=>dictionary!{"Names"=>pairs}},
        );
    }
}

// Rebase disjoint source ID spaces without sorting page objects or
// constructing a per-reference replacement map. Sparse inputs use lopdf.
fn rebase(d: &mut Document, base: u32) -> R<()> {
    if d.max_id > 2_000_000
        || d.max_id as usize > d.objects.len() * 4 + 256
        || d.objects
            .last_key_value()
            .is_some_and(|(k, _)| k.0 > d.max_id)
    {
        d.renumber_objects_with(base.checked_add(1).ok_or("object overflow")?);
        return Ok(());
    }
    if base == 0 {
        return Ok(());
    }
    let max = base.checked_add(d.max_id).ok_or("object overflow")?;
    fn shift(root_obj: &mut Object, base: u32) -> R<()> {
        let mut stack = vec![root_obj];
        let mut work = 0usize;
        while let Some(o) = stack.pop() {
            work += 1;
            if work > 5_000_000 {
                return err("object graph work limit during rebase");
            }
            match o {
                Object::Reference(id) => {
                    id.0 = id.0.checked_add(base).ok_or("reference overflow")?;
                }
                Object::Array(a) => {
                    for value in a.iter_mut() {
                        stack.push(value);
                    }
                }
                Object::Dictionary(dict) => {
                    for (_, v) in dict.iter_mut() {
                        stack.push(v);
                    }
                }
                Object::Stream(stream) => {
                    for (_, v) in stream.dict.iter_mut() {
                        stack.push(v);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    for (_, v) in d.trailer.iter_mut() {
        shift(v, base)?;
    }
    for obj in d.objects.values_mut() {
        shift(obj, base)?;
    }
    d.objects = std::mem::take(&mut d.objects)
        .into_iter()
        .map(|((i, g), o)| ((i + base, g), o))
        .collect();
    d.max_id = max;
    Ok(())
}
fn merge(inputs: &[String]) -> R<Document> {
    let mut attachments = Attachments::default();
    let mut out = Document::with_version("1.7");
    let mut all = Vec::new();
    let mut outlines = Vec::new();
    let mut metadata = None;
    let mut labels = Vec::new();
    let mut any_labels = false;
    for p in inputs {
        let mut d = load_mode(p, true)?;
        check_plain(&d)?;
        let ids = pages(&d);
        materialize(&mut d, &ids)?;
        rebase(&mut d, out.max_id)?;
        attachments.collect(&d)?;
        let ids = pages(&d);
        let keep: BTreeSet<_> = ids.iter().copied().collect();
        if let Some(ls) = page_labels(&d, ids.len())? {
            any_labels = true;
            labels.extend(ls);
        } else {
            labels.extend((1..=ids.len()).map(|i| i.to_string()));
        }
        let names = named_destinations(&d)?;
        outlines.extend(collect_outlines(&d, &names, &keep)?);
        rewrite_links(&mut d, &ids, &names, &keep)?;
        all.extend(ids);
        out.max_id = d.max_id;
        // First source with metadata wins; page content is never rewritten.
        if out.trailer.get(b"Info").is_err() {
            if let Ok(v) = d.trailer.get(b"Info") {
                out.trailer.set("Info", v.clone());
            }
        }
        if metadata.is_none() {
            metadata = d.catalog()?.get(b"Metadata").ok().cloned();
        }
        out.objects.extend(d.objects);
    }
    let tree = new_tree(&mut out, &all)?;
    let mut catalog = dictionary! {"Type"=>"Catalog","Pages"=>tree};
    attachments.install(&mut catalog);
    if let Some(m) = metadata {
        catalog.set("Metadata", m);
    }
    let root = out.add_object(catalog);
    out.trailer.set("Root", root);
    install_outlines(&mut out, &outlines)?;
    if any_labels {
        install_labels(&mut out, &labels)?;
    }
    out.prune_objects();
    eprintln!("note: merge preserves source outline trees and local links; first available Info/XMP wins; catalog attachments retained; tags not merged");
    Ok(out)
}
// Append updated dictionaries to a fresh output for a conventional classic
// xref via zero-copy mmap streaming. The original file stays immutable and
// no heap copy of the input PDF is allocated.
fn rotate_file(input: &str, output: &str, selection: &str, angle: i32) -> R<()> {
    if angle % 90 != 0 {
        return err("angle must be a multiple of 90");
    }
    let bytes = map_input(input)?;
    let slice = (*bytes).as_ref();
    let mut d = parse_input(bytes.clone(), true)?;
    editable(&d)?;
    let ps = pages(&d);
    let ids = select(selection, ps.len())?;
    for &i in &ids {
        let id = ps[i - 1];
        let old = inherited(&d, id, b"Rotate")
            .and_then(|v| v.as_i64().ok())
            .unwrap_or(0);
        d.get_dictionary_mut(id)?.set(
            "Rotate",
            (old.rem_euclid(360) + angle as i64).rem_euclid(360),
        );
    }
    let incremental = slice.starts_with(b"%PDF-")
        && slice.trim_ascii_end().ends_with(b"%%EOF")
        && d.xref_start > 0
        && slice
            .get(d.xref_start..)
            .is_some_and(|s| s.starts_with(b"xref"))
        && !d.trailer.has(b"XRefStm")
        && !d.trailer.has(b"Encrypt")
        && matches!(
            d.reference_table.cross_reference_type,
            lopdf::xref::XrefType::CrossReferenceTable
        )
        && d.max_id <= 2_000_000
        && !d
            .objects
            .values()
            .any(|o| o.as_dict().is_ok_and(|d| d.has(b"Linearized")))
        && std::env::var_os("SHUNYA_FULL_REWRITE").is_none();
    if !incremental {
        return save(&mut d, output);
    }
    let mut changed = BTreeMap::new();
    for i in ids {
        let id = ps[i - 1];
        changed.insert(id, d.objects.remove(&id).ok_or("missing page")?);
    }
    let prev_xref = d.xref_start;
    let size = d.max_id + 1;
    let mut trailer = d.trailer.clone();
    trailer.set("Size", size as i64);
    trailer.set("Prev", prev_xref as i64);
    d.objects.clear();
    publish(output, |f| {
        f.write_all(slice)?;
        let mut pos = slice.len();
        if slice.last() != Some(&b'\n') {
            f.write_all(b"\n")?;
            pos += 1;
        }
        let mut offsets: Vec<(u32, u16, usize)> = Vec::with_capacity(changed.len());
        let mut obj_buf = Vec::with_capacity(512);
        for (&(id, gen), obj) in &changed {
            offsets.push((id, gen, pos));
            obj_buf.clear();
            write!(&mut obj_buf, "{id} {gen} obj\n")?;
            lopdf::Writer::write_object(&mut obj_buf, obj)?;
            obj_buf.extend_from_slice(b"\nendobj\n");
            f.write_all(&obj_buf)?;
            pos += obj_buf.len();
        }
        let xref_pos = pos;
        f.write_all(b"xref\n")?;
        // Write compact contiguous subsections for updated objects
        let mut idx = 0;
        while idx < offsets.len() {
            let start_id = offsets[idx].0;
            let mut end = idx + 1;
            while end < offsets.len() && offsets[end].0 == offsets[end - 1].0 + 1 {
                end += 1;
            }
            writeln!(f, "{start_id} {}", end - idx)?;
            for &(_, gen, off) in &offsets[idx..end] {
                writeln!(f, "{off:010} {gen:05} n ")?;
            }
            idx = end;
        }
        f.write_all(b"trailer\n")?;
        let mut tr_buf = Vec::with_capacity(256);
        lopdf::Writer::write_object(&mut tr_buf, &Object::Dictionary(trailer))?;
        f.write_all(&tr_buf)?;
        write!(f, "\nstartxref\n{xref_pos}\n%%EOF\n")?;
        Ok(())
    })
}
fn metadata(d: &Document) -> R<()> {
    let pairs = d
        .trailer
        .get(b"Info")
        .ok()
        .and_then(|v| dict(d, v).ok())
        .map(|m| {
            m.iter()
                .map(|(k, v)| format!("{}:{}", q(&String::from_utf8_lossy(k)), q(&obj_text(v))))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    println!(
        "{{\"pages\":{},\"metadata\":{{{}}}}}",
        pages(d).len(),
        pairs.join(",")
    );
    Ok(())
}
fn set_metadata(d: &mut Document, sets: &[String]) -> R<()> {
    let mut info = d
        .trailer
        .get(b"Info")
        .ok()
        .and_then(|v| dict(d, v).ok())
        .cloned()
        .unwrap_or_default();
    for s in sets {
        let (k, v) = s.split_once('=').ok_or("expected Key=Value")?;
        if ![
            "Title",
            "Author",
            "Subject",
            "Keywords",
            "Creator",
            "Producer",
            "CreationDate",
            "ModDate",
        ]
        .contains(&k)
        {
            return err("unsupported metadata key");
        }
        info.set(k, text_string(v));
    }
    let id = d.add_object(info);
    d.trailer.set("Info", id);
    if d.catalog()?.has(b"Metadata") {
        eprintln!("note: XMP metadata is unchanged; Info dictionary updated");
    }
    Ok(())
}
fn add_bookmark(d: &mut Document, page: usize, title: &str) -> R<()> {
    let ps = pages(d);
    let dest = *ps
        .get(page.checked_sub(1).ok_or("page starts at 1")?)
        .ok_or("page out of range")?;
    let root = match d.catalog()?.get(b"Outlines") {
        Ok(o) => o.as_reference()?,
        Err(_) => {
            let id = d.add_object(dictionary! {"Type"=>"Outlines","Count"=>0});
            d.catalog_mut()?.set("Outlines", id);
            id
        }
    };
    let last = d
        .get_dictionary(root)?
        .get(b"Last")
        .ok()
        .and_then(|x| x.as_reference().ok());
    let mut item = dictionary! {"Title"=>text_string(title),"Parent"=>root,"Dest"=>vec![Object::Reference(dest),Object::Name(b"Fit".to_vec())]};
    if let Some(last) = last {
        item.set("Prev", last)
    }
    let id = d.add_object(item);
    if let Some(last) = last {
        d.get_dictionary_mut(last)?.set("Next", id);
    }
    let r = d.get_dictionary_mut(root)?;
    if last.is_none() {
        r.set("First", id)
    }
    let count = r.get(b"Count").and_then(Object::as_i64).unwrap_or(0);
    r.set("Count", count.max(0) + 1);
    r.set("Last", id);
    Ok(())
}
fn destination(d: &Document, o: &Object) -> Option<usize> {
    let names = named_destinations(d).ok()?;
    let p = target_id(&direct_dest(d, o, &names)?)?;
    pages(d).iter().position(|x| *x == p).map(|i| i + 1)
}
fn bookmarks(d: &Document) -> R<()> {
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    let mut pending = Vec::new();
    if let Ok(root) = d.catalog()?.get(b"Outlines") {
        if let Ok(x) = dict(d, root)?.get(b"First").and_then(Object::as_reference) {
            pending.push((x, 0));
        }
    }
    while let Some((id, depth)) = pending.pop() {
        if depth > 64 || seen.len() > 100000 || !seen.insert(id) {
            continue;
        }
        let a = d.get_dictionary(id)?;
        let title = a.get(b"Title").map(obj_text).unwrap_or_default();
        let dest = a
            .get(b"Dest")
            .ok()
            .or_else(|| {
                a.get(b"A")
                    .ok()
                    .and_then(|o| dict(d, o).ok())
                    .and_then(|a| a.get(b"D").ok())
            })
            .and_then(|o| destination(d, o));
        result.push(format!(
            "{{\"title\":{},\"depth\":{},\"page\":{}}}",
            q(&title),
            depth,
            dest.map(|x| x.to_string()).unwrap_or("null".into())
        ));
        if let Ok(n) = a.get(b"Next").and_then(Object::as_reference) {
            pending.push((n, depth));
        }
        if let Ok(n) = a.get(b"First").and_then(Object::as_reference) {
            pending.push((n, depth + 1));
        }
    }
    println!("[{}]", result.join(","));
    Ok(())
}
fn links(d: &Document) -> R<()> {
    let mut result = Vec::new();
    for (i, id) in pages(d).into_iter().enumerate() {
        for a in d.get_page_annotations(id).unwrap_or_default() {
            if a.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Link") {
                continue;
            }
            let action = a.get(b"A").ok().and_then(|o| dict(d, o).ok());
            let uri = action.and_then(|x| x.get(b"URI").ok()).map(obj_text);
            let dest = a
                .get(b"Dest")
                .ok()
                .or_else(|| action.and_then(|a| a.get(b"D").ok()))
                .and_then(|v| destination(d, v));
            result.push(format!(
                "{{\"page\":{},\"uri\":{},\"target_page\":{}}}",
                i + 1,
                uri.as_deref().map(q).unwrap_or("null".into()),
                dest.map(|x| x.to_string()).unwrap_or("null".into())
            ));
        }
    }
    println!("[{}]", result.join(","));
    Ok(())
}
fn add_link(d: &mut Document, page: usize, rect: &str, target: &str) -> R<()> {
    let ps = pages(d);
    let p = *ps
        .get(page.checked_sub(1).ok_or("invalid page")?)
        .ok_or("page out of range")?;
    let r: Vec<f32> = rect.split(',').map(str::parse).collect::<Result<_, _>>()?;
    if r.len() != 4 || r.iter().any(|x| !x.is_finite()) || r[0] >= r[2] || r[1] >= r[3] {
        return err("rect must be x0,y0,x1,y1 in PDF coordinates");
    }
    let mut a = dictionary! {"Type"=>"Annot","Subtype"=>"Link","Rect"=>r.into_iter().map(Object::Real).collect::<Vec<_>>(),"Border"=>vec![0.into(),0.into(),0.into()],"P"=>p};
    if let Some(v) = target.strip_prefix("page:") {
        let j: usize = v.parse()?;
        let t = *ps
            .get(j.checked_sub(1).ok_or("invalid page")?)
            .ok_or("page out of range")?;
        a.set(
            "Dest",
            vec![
                Object::Reference(t),
                Object::Name(b"XYZ".to_vec()),
                Object::Null,
                Object::Null,
                Object::Null,
            ],
        );
    } else if target.starts_with("https://")
        || target.starts_with("http://")
        || target.starts_with("mailto:")
    {
        a.set(
            "A",
            dictionary! {"S"=>"URI","URI"=>Object::string_literal(target)},
        );
    } else {
        return err("link must be http(s), mailto or page:N");
    }
    let mut arr = d
        .get_dictionary(p)?
        .get(b"Annots")
        .ok()
        .and_then(|o| deref(d, o).ok())
        .and_then(|o| o.as_array().ok())
        .cloned()
        .unwrap_or_default();
    arr.push(d.add_object(a).into());
    d.get_dictionary_mut(p)?.set("Annots", arr);
    Ok(())
}
fn png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let mut crc = crc32fast::Hasher::new();
    crc.update(tag);
    crc.update(data);
    out.extend_from_slice(&crc.finalize().to_be_bytes());
}
fn png(data: &[u8], w: u32, h: u32, channels: usize) -> R<Vec<u8>> {
    use flate2::{write::ZlibEncoder, Compression};
    let row = (w as usize).checked_mul(channels).ok_or("size")?;
    let len = row.checked_mul(h as usize).ok_or("size")?;
    if len != data.len() || len > 128 * 1024 * 1024 || row == 0 {
        return err("unsupported image sample length");
    }
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    for r in data.chunks_exact(row) {
        z.write_all(&[0])?;
        z.write_all(r)?;
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::from(w.to_be_bytes());
    header.extend_from_slice(&h.to_be_bytes());
    header.extend_from_slice(&[8, if channels == 3 { 2 } else { 0 }, 0, 0, 0]);
    png_chunk(&mut out, b"IHDR", &header);
    png_chunk(&mut out, b"IDAT", &z.finish()?);
    png_chunk(&mut out, b"IEND", &[]);
    Ok(out)
}
fn images(d: &Document, folder: &str) -> R<()> {
    let root = Path::new(folder);
    fs::create_dir(root)?;
    let mut records = Vec::new();
    for (&id, o) in &d.objects {
        let Ok(s) = o.as_stream() else { continue };
        if s.dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Image") {
            continue;
        }
        let w = s.dict.get(b"Width").and_then(Object::as_i64).unwrap_or(0);
        let h = s.dict.get(b"Height").and_then(Object::as_i64).unwrap_or(0);
        let filters = s.filters().unwrap_or_default();
        let cs = s
            .dict
            .get(b"ColorSpace")
            .and_then(Object::as_name)
            .unwrap_or(b"");
        let bpc = s
            .dict
            .get(b"BitsPerComponent")
            .and_then(Object::as_i64)
            .unwrap_or(0);
        let (ext, data, status) = if filters == [b"DCTDecode".as_slice()] {
            ("jpg", s.content.clone(), "encoded original; masks separate")
        } else if filters == [b"JPXDecode".as_slice()] {
            ("jp2", s.content.clone(), "encoded original; masks separate")
        } else if w > 0
            && h > 0
            && w <= 32768
            && h <= 32768
            && w * h <= 40_000_000
            && bpc == 8
            && (cs == b"DeviceRGB" || cs == b"DeviceGray")
            && !s.dict.has(b"Decode")
            && !s.dict.has(b"Mask")
            && !s.dict.has(b"SMask")
        {
            let decoded = if filters.is_empty() {
                Ok(s.content.clone())
            } else {
                s.decompressed_content()
            };
            match decoded.ok().and_then(|x| {
                png(
                    &x,
                    w as u32,
                    h as u32,
                    if cs == b"DeviceRGB" { 3 } else { 1 },
                )
                .ok()
            }) {
                Some(x) => ("png", x, "decoded pixels"),
                None => (
                    "bin",
                    s.content.clone(),
                    "raw stream; unsupported decoder or sample format",
                ),
            }
        } else {
            (
                "bin",
                s.content.clone(),
                "raw stream; unsupported color/mask/filter",
            )
        };
        let filename = format!("image-{}-{}.{}", id.0, id.1, ext);
        fs::write(root.join(&filename), data)?;
        records.push(format!(
            "{{\"file\":{},\"width\":{},\"height\":{},\"status\":{},\"filters\":[{}]}}",
            q(&filename),
            w,
            h,
            q(status),
            filters
                .iter()
                .map(|f| q(&String::from_utf8_lossy(f)))
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    fs::write(
        root.join("manifest.json"),
        format!("[{}]\n", records.join(",")),
    )?;
    Ok(())
}
fn encrypt(d: &mut Document) -> R<()> {
    let user =
        std::env::var("SHUNYA_PDF_NEW_PASSWORD").map_err(|_| "set SHUNYA_PDF_NEW_PASSWORD")?;
    let owner =
        std::env::var("SHUNYA_PDF_OWNER_PASSWORD").map_err(|_| "set SHUNYA_PDF_OWNER_PASSWORD")?;
    if user.is_empty() || owner.is_empty() || owner == user {
        return err("use distinct nonempty user/owner passwords");
    }
    let mut key = [0u8; 32];
    rand::rng().fill_bytes(&mut key);
    let mut filters: BTreeMap<Vec<u8>, Arc<dyn CryptFilter>> = BTreeMap::new();
    filters.insert(b"StdCF".to_vec(), Arc::new(Aes256CryptFilter));
    d.version = "2.0".into();
    let state = EncryptionState::try_from(EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: filters,
        file_encryption_key: &key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: &owner,
        user_password: &user,
        permissions: Permissions::all(),
    })?;
    d.encrypt(&state)?;
    Ok(())
}
#[derive(Clone)]
struct Widget {
    page: ObjectId,
    id: ObjectId,
    field: ObjectId,
    name: String,
    kind: Vec<u8>,
    flags: i64,
}
fn widgets(d: &Document) -> R<Vec<Widget>> {
    if let Ok(a) = d.catalog()?.get(b"AcroForm") {
        if dict(d, a)?.has(b"XFA") {
            return err("XFA forms unsupported");
        }
    }
    let mut out = Vec::new();
    for p in pages(d) {
        let ann = d
            .get_dictionary(p)?
            .get(b"Annots")
            .ok()
            .and_then(|x| deref(d, x).ok())
            .and_then(|x| x.as_array().ok())
            .cloned()
            .unwrap_or_default();
        for o in ann {
            let Some(id) = o.as_reference().ok() else {
                continue;
            };
            let a = d.get_dictionary(id)?;
            if a.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Widget") {
                continue;
            }
            let mut name = Vec::new();
            let mut ft = None;
            let mut flags = None;
            let mut field = id;
            let mut cur = id;
            let mut seen = BTreeSet::new();
            for _ in 0..64 {
                if !seen.insert(cur) {
                    return err("cyclic form field");
                }
                let a = d.get_dictionary(cur)?;
                if let Ok(t) = a.get(b"T") {
                    name.push(obj_text(t));
                    if name.len() == 1 {
                        field = cur;
                    }
                }
                if ft.is_none() {
                    ft = a
                        .get(b"FT")
                        .ok()
                        .and_then(|x| x.as_name().ok())
                        .map(|x| x.to_vec());
                }
                if flags.is_none() {
                    flags = a.get(b"Ff").and_then(Object::as_i64).ok();
                }
                match a.get(b"Parent").and_then(Object::as_reference) {
                    Ok(n) => cur = n,
                    Err(_) => break,
                }
            }
            name.reverse();
            out.push(Widget {
                page: p,
                id,
                field,
                name: name.join("."),
                kind: ft.unwrap_or_default(),
                flags: flags.unwrap_or(0),
            });
        }
    }
    Ok(out)
}
fn forms(d: &Document) -> R<()> {
    let mut seen = BTreeSet::new();
    let mut r = Vec::new();
    for w in widgets(d)? {
        if !seen.insert(w.field) {
            continue;
        }
        let value = if w.flags & 8192 != 0 {
            "".into()
        } else {
            d.get_dictionary(w.field)?
                .get(b"V")
                .map(|o| {
                    if let Ok(a) = o.as_array() {
                        a.iter().map(obj_text).collect::<Vec<_>>().join("\n")
                    } else {
                        obj_text(o)
                    }
                })
                .unwrap_or_default()
        };
        r.push(format!(
            "{{\"name\":{},\"type\":{},\"value\":{},\"flags\":{}}}",
            q(&w.name),
            q(&String::from_utf8_lossy(&w.kind)),
            q(&value),
            w.flags
        ));
    }
    println!("[{}]", r.join(","));
    Ok(())
}
fn rect(a: &Dictionary, key: &[u8]) -> R<[f32; 4]> {
    let r: Vec<_> = a
        .get(key)?
        .as_array()?
        .iter()
        .map(Object::as_float)
        .collect::<Result<_, _>>()?;
    let r: [f32; 4] = r.try_into().map_err(|_| "invalid rectangle")?;
    if r.iter().any(|x| !x.is_finite()) || r[0] >= r[2] || r[1] >= r[3] {
        return err("invalid rectangle");
    }
    Ok(r)
}
// Standard Helvetica widths in thousandths of an em; bounded appearance generation.
fn text_width(s: &str) -> f32 {
    s.bytes()
        .map(|c| match c {
            b' ' | b'i' | b'l' | b'I' | b'.' | b',' | b':' | b';' | b'!' | b'\'' => 0.278,
            b'm' | b'w' | b'M' | b'W' => 0.89,
            b'A'..=b'Z' => 0.72,
            _ => 0.59,
        })
        .sum()
}
fn lines_at(value: &str, max: f32) -> Vec<String> {
    let mut result = Vec::new();
    for paragraph in value.split('\n') {
        let mut line = String::new();
        let mut used = 0.;
        for word in paragraph.split(' ') {
            if !line.is_empty() && used + 0.278 + text_width(word) > max {
                result.push(std::mem::take(&mut line));
                used = 0.;
            }
            if !line.is_empty() {
                line.push(' ');
                used += 0.278;
            }
            for c in word.chars() {
                let cw = text_width(&c.to_string());
                if !line.is_empty() && used + cw > max {
                    result.push(std::mem::take(&mut line));
                    used = 0.;
                }
                line.push(c);
                used += cw;
            }
        }
        result.push(line);
    }
    result
}
fn appearance(
    d: &mut Document,
    w: &Widget,
    body: &str,
    font: ObjectId,
    width: f32,
    height: f32,
) -> R<()> {
    let data=format!("q 0 0 {width} {height} re W n 1 1 1 rg 0 0 {width} {height} re f 0 G 0.5 w 0.25 0.25 {} {} re S {body} Q",width-0.5,height-0.5);
    let resources = dictionary! {"Font"=>dictionary!{"ShF"=>font}};
    let ap = Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Form","FormType"=>1,"BBox"=>vec![0.into(),0.into(),width.into(),height.into()],"Resources"=>resources},
        data.into_bytes(),
    );
    let id = d.add_object(ap);
    d.get_dictionary_mut(w.id)?.set("AP", dictionary! {"N"=>id});
    Ok(())
}
fn show_text(value: &str, size: f32, x: f32, y: f32) -> String {
    let encoded = value
        .bytes()
        .map(|b| format!("{b:02X}"))
        .collect::<String>();
    format!("BT /ShF {size} Tf 0 g 1 0 0 1 {x} {y} Tm <{encoded}> Tj ET ")
}
fn text_appearance(d: &mut Document, w: &Widget, value: &str, font: ObjectId) -> R<()> {
    let value = value.replace("\r\n", "\n").replace('\r', "\n");
    if value.len() > 16384
        || !value.is_ascii()
        || value.bytes().any(|x| (x < 32 && x != 10) || x == 127)
    {
        return err("native text appearance supports bounded printable ASCII and line breaks");
    }
    if w.flags & (8192 | 33554432) != 0 {
        return err("password or rich text field unsupported");
    }
    let multi = w.flags & 4096 != 0;
    let comb = w.flags & 16777216 != 0;
    if !multi && value.contains('\n') {
        return err("line breaks require a multiline field");
    }
    let maxlen = inherited(d, w.id, b"MaxLen")
        .and_then(|v| v.as_i64().ok())
        .filter(|v| *v > 0);
    if maxlen.is_some_and(|n| value.len() > n as usize) {
        return err("value exceeds field MaxLen");
    }
    let r = rect(d.get_dictionary(w.id)?, b"Rect")?;
    let width = r[2] - r[0];
    let height = r[3] - r[1];
    if width <= 4. || height <= 4. {
        return err("field too small for appearance");
    }
    let align = inherited(d, w.id, b"Q")
        .and_then(|v| v.as_i64().ok())
        .unwrap_or(0);
    let mut body = String::new();
    if comb {
        let n = maxlen
            .filter(|n| *n <= 1024)
            .ok_or("comb requires reasonable MaxLen")? as f32;
        if multi {
            return err("comb cannot be multiline");
        }
        let cell = width / n;
        let size = 12f32.min(height - 4.).min(cell - 1.);
        if size < 1. {
            return err("comb cells too small");
        }
        for (i, c) in value.chars().enumerate() {
            let c = c.to_string();
            body.push_str(&show_text(
                &c,
                size,
                cell * (i as f32 + 0.5) - text_width(&c) * size / 2.,
                (height - size) / 2.,
            ));
        }
    } else if multi {
        let mut size = 12f32.min(height - 4.);
        let lines = loop {
            let ls = lines_at(&value, (width - 4.) / size);
            if ls.len() as f32 * size * 1.2 <= height - 4. {
                break ls;
            }
            size -= 0.5;
            if size < 1. {
                return err("multiline value does not fit");
            }
        };
        for (i, line) in lines.iter().enumerate() {
            let tw = text_width(line) * size;
            let x = match align {
                1 => (width - tw) / 2.,
                2 => width - tw - 2.,
                _ => 2.,
            };
            body.push_str(&show_text(
                line,
                size,
                x.max(2.),
                height - 2. - size - i as f32 * size * 1.2,
            ));
        }
    } else {
        let size = 12f32
            .min(height - 4.)
            .min((width - 4.) / text_width(&value).max(0.1));
        if size < 1. {
            return err("value does not fit field");
        }
        let tw = text_width(&value) * size;
        let x = match align {
            1 => (width - tw) / 2.,
            2 => width - tw - 2.,
            _ => 2.,
        };
        body.push_str(&show_text(&value, size, x.max(2.), (height - size) / 2.));
    }
    appearance(d, w, &body, font, width, height)
}
fn choice_fill(d: &mut Document, w: &Widget, value: &str, font: ObjectId) -> R<()> {
    let opts = inherited(d, w.id, b"Opt").ok_or("choice field lacks options")?;
    let mut options = Vec::new();
    for item in deref(d, &opts)?.as_array()? {
        let item = deref(d, item)?;
        let pair = if let Ok(a) = item.as_array() {
            if a.len() != 2 {
                return err("invalid choice option");
            }
            (obj_text(&a[0]), obj_text(&a[1]))
        } else {
            let s = obj_text(item);
            (s.clone(), s)
        };
        options.push(pair);
    }
    let combo = w.flags & 131072 != 0;
    let multi = w.flags & 2097152 != 0;
    let requested: Vec<_> = if multi && !combo {
        value.split('\n').collect()
    } else {
        vec![value]
    };
    let mut selected = Vec::new();
    let mut labels = Vec::new();
    for v in requested {
        if let Some(i) = options.iter().position(|x| x.0 == v) {
            if !selected.contains(&i) {
                selected.push(i);
                labels.push(options[i].1.clone());
            }
        } else if combo && w.flags & 262144 != 0 {
            labels.push(v.to_owned());
        } else {
            return err("choice value not an export option");
        }
    }
    selected.sort_unstable();
    if combo {
        text_appearance(d, w, &labels.join(" "), font)?;
    } else {
        let r = rect(d.get_dictionary(w.id)?, b"Rect")?;
        let (width, height) = (r[2] - r[0], r[3] - r[1]);
        let size = 10f32.min(height - 4.);
        if size < 1. {
            return err("list box too small");
        }
        let visible = ((height - 2.) / (size * 1.2)).floor().max(1.) as usize;
        let top = selected
            .first()
            .copied()
            .unwrap_or(0)
            .min(options.len().saturating_sub(visible));
        let mut body = String::new();
        for (j, (i, (_, label))) in options
            .iter()
            .enumerate()
            .skip(top)
            .take(visible)
            .enumerate()
        {
            if !label.is_ascii() || label.bytes().any(|b| b < 32 || b == 127) {
                return err("non-ASCII choice appearance");
            }
            let y = height - size - 2. - j as f32 * size * 1.2;
            if selected.contains(&i) {
                body.push_str(&format!(
                    "0.7 0.85 1 rg 1 {} {} {} re f ",
                    y - 2.,
                    width - 2.,
                    size * 1.2
                ));
            }
            let sz = size.min((width - 4.) / text_width(label).max(0.1));
            body.push_str(&show_text(label, sz, 2., y));
        }
        appearance(d, w, &body, font, width, height)?;
        d.get_dictionary_mut(w.field)?.set("TI", top as i64);
    }
    let f = d.get_dictionary_mut(w.field)?;
    if multi && !combo {
        f.set(
            "V",
            selected
                .iter()
                .map(|i| text_string(&options[*i].0))
                .collect::<Vec<_>>(),
        );
    } else {
        f.set("V", text_string(value));
    }
    if selected.is_empty() {
        f.remove(b"I");
    } else {
        f.set(
            "I",
            selected
                .iter()
                .map(|i| Object::Integer(*i as i64))
                .collect::<Vec<_>>(),
        );
    }
    Ok(())
}
fn button_states(d: &Document, w: &Widget) -> R<Vec<Vec<u8>>> {
    let a = d.get_dictionary(w.id)?;
    let ap = dict(d, a.get(b"AP")?)?;
    let normal = dict(d, ap.get(b"N")?)?;
    Ok(normal
        .iter()
        .filter(|(_, v)| deref(d, v).is_ok_and(|v| v.as_stream().is_ok()))
        .map(|(k, _)| k.clone())
        .collect())
}
fn fill(d: &mut Document, sets: &[String]) -> R<()> {
    let all = widgets(d)?;
    let font=d.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
    for s in sets {
        let (name, value) = s.split_once('=').ok_or("expected field=value")?;
        let ws: Vec<_> = all.iter().filter(|w| w.name == name).collect();
        if ws.is_empty() {
            return err(format!("field not found: {name}"));
        }
        if ws.iter().any(|w| w.flags & 1 != 0) {
            return err("read-only field");
        }
        if ws.iter().all(|w| w.kind == b"Tx") {
            for w in ws {
                text_appearance(d, w, value, font)?;
                d.get_dictionary_mut(w.field)?.set(
                    "V",
                    if value.contains(['\n', '\r']) {
                        Object::String(
                            lopdf::encode_utf16_be(
                                &value.replace("\r\n", "\n").replace('\r', "\n"),
                            ),
                            lopdf::StringFormat::Hexadecimal,
                        )
                    } else {
                        text_string(value)
                    },
                );
            }
        } else if ws.iter().all(|w| w.kind == b"Ch") {
            for w in ws {
                choice_fill(d, w, value, font)?;
            }
        } else if ws.iter().all(|w| w.kind == b"Btn" && w.flags & 65536 == 0) {
            let mut matched = value == "Off";
            let mut choices = Vec::new();
            for w in &ws {
                let states = button_states(d, w)?;
                let on = states.iter().any(|s| s == value.as_bytes());
                matched |= on;
                choices.push(on);
            }
            if !matched {
                return err("invalid button export state; use an existing appearance state or Off");
            }
            for (w, on) in ws.into_iter().zip(choices) {
                d.get_dictionary_mut(w.field)?
                    .set("V", Object::Name(value.as_bytes().to_vec()));
                d.get_dictionary_mut(w.id)?.set(
                    "AS",
                    Object::Name(if on {
                        value.as_bytes().to_vec()
                    } else {
                        b"Off".to_vec()
                    }),
                );
            }
        } else {
            return err(
                "unsupported field type (only text, choice and existing checkbox/radio states)",
            );
        }
    }
    let acro = d.catalog()?.get(b"AcroForm")?.clone();
    if let Ok(id) = acro.as_reference() {
        d.get_dictionary_mut(id)?.set("NeedAppearances", false);
    } else if let Ok(mut a) = acro.as_dict().cloned() {
        a.set("NeedAppearances", false);
        d.catalog_mut()?.set("AcroForm", a);
    }
    Ok(())
}
fn flatten(d: &mut Document) -> R<()> {
    let ws = widgets(d)?;
    if let Ok(a) = d.catalog()?.get(b"AcroForm") {
        let form = dict(d, a)?;
        let fields = deref(d, form.get(b"Fields")?)?.as_array()?;
        let ids: BTreeSet<_> = ws.iter().map(|w| w.id).collect();
        let mut pending = fields.clone();
        let mut seen = BTreeSet::new();
        while let Some(o) = pending.pop() {
            let id = o.as_reference()?;
            if !seen.insert(id) || seen.len() > 100000 {
                return err("invalid form field tree");
            }
            let node = d.get_dictionary(id)?;
            if let Ok(kids) = node.get(b"Kids") {
                pending.extend(deref(d, kids)?.as_array()?.iter().cloned());
            } else if !ids.contains(&id) {
                return err("form contains a non-page field; flatten would lose it");
            }
        }
    }
    let mut by_page: BTreeMap<ObjectId, Vec<Widget>> = BTreeMap::new();
    for w in ws {
        if w.kind == b"Sig" {
            return err("signature field cannot be flattened");
        }
        by_page.entry(w.page).or_default().push(w);
    }
    for (p, ws) in by_page {
        let mut res = inherited(d, p, b"Resources")
            .and_then(|x| dict(d, &x).ok().cloned())
            .unwrap_or_default();
        let mut xobj = res
            .get(b"XObject")
            .ok()
            .and_then(|x| dict(d, x).ok())
            .cloned()
            .unwrap_or_default();
        // Keep the original encoded content streams byte-for-byte and isolate
        // their graphics state by wrapping the Contents array in q / Q.
        let old = d
            .get_dictionary(p)?
            .get(b"Contents")
            .ok()
            .map(|o| {
                let v = deref(d, o)?;
                if let Ok(a) = v.as_array() {
                    Ok::<_, Box<dyn Error>>(a.clone())
                } else if v.as_stream().is_ok() {
                    Ok(vec![o.clone()])
                } else {
                    err("invalid page content")
                }
            })
            .transpose()?
            .unwrap_or_default();
        let mut content = b"\nQ\n".to_vec();
        let mut removed = BTreeSet::new();
        for w in ws {
            let a = d.get_dictionary(w.id)?;
            let flags = a.get(b"F").and_then(Object::as_i64).unwrap_or(0);
            if flags & 35 != 0 {
                return err(
                    "hidden/invisible/no-view widget: flatten would change visibility semantics",
                );
            }
            let r = rect(a, b"Rect")?;
            let ap = dict(d, a.get(b"AP")?)?;
            let n = ap.get(b"N")?;
            let normal = deref(d, n)?;
            let chosen = if normal.as_stream().is_ok() {
                n.clone()
            } else {
                let state = a.get(b"AS")?.as_name()?;
                normal.as_dict()?.get(state)?.clone()
            };
            let stream = deref(d, &chosen)?.as_stream()?.clone();
            let bb = rect(&stream.dict, b"BBox")?;
            let m = stream
                .dict
                .get(b"Matrix")
                .ok()
                .map(|o| {
                    o.as_array().and_then(|a| {
                        a.iter()
                            .map(Object::as_float)
                            .collect::<Result<Vec<_>, _>>()
                    })
                })
                .transpose()?
                .unwrap_or(vec![1., 0., 0., 1., 0., 0.]);
            if m.len() != 6 || m.iter().any(|v| !v.is_finite()) {
                return err("invalid appearance matrix");
            }
            let mut b = [
                f32::INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
            ];
            for x in [bb[0], bb[2]] {
                for y in [bb[1], bb[3]] {
                    let x0 = m[0] * x + m[2] * y + m[4];
                    let y0 = m[1] * x + m[3] * y + m[5];
                    b[0] = b[0].min(x0);
                    b[1] = b[1].min(y0);
                    b[2] = b[2].max(x0);
                    b[3] = b[3].max(y0);
                }
            }
            if b[2] <= b[0] || b[3] <= b[1] {
                return err("degenerate appearance");
            }
            let sx = (r[2] - r[0]) / (b[2] - b[0]);
            let sy = (r[3] - r[1]) / (b[3] - b[1]);
            let mut name = format!("ShFlat{}", w.id.0);
            while xobj.has(name.as_bytes()) {
                name.push('_');
            }
            let id = chosen
                .as_reference()
                .unwrap_or_else(|_| d.add_object(stream));
            xobj.set(name.as_bytes(), id);
            content.extend(
                format!(
                    "q {sx} 0 0 {sy} {} {} cm /{name} Do Q\n",
                    r[0] - sx * b[0],
                    r[1] - sy * b[1]
                )
                .as_bytes(),
            );
            removed.insert(w.id);
        }
        res.set("XObject", xobj);
        let ann = d
            .get_dictionary(p)?
            .get(b"Annots")
            .ok()
            .and_then(|o| deref(d, o).ok())
            .and_then(|o| o.as_array().ok())
            .cloned()
            .unwrap_or_default();
        let remain: Vec<_> = ann
            .into_iter()
            .filter(|o| o.as_reference().map_or(true, |id| !removed.contains(&id)))
            .collect();
        let prefix = d.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
        let suffix = d.add_object(Stream::new(Dictionary::new(), content));
        let mut contents = vec![Object::Reference(prefix)];
        contents.extend(old);
        contents.push(Object::Reference(suffix));
        let a = d.get_dictionary_mut(p)?;
        a.set("Resources", res);
        a.set("Contents", contents);
        a.set("Annots", remain);
    }
    d.catalog_mut()?.remove(b"AcroForm");
    d.prune_objects();
    Ok(())
}
fn audit(path: &str) -> R<()> {
    let raw = map_input(path)?;
    let eof_count = (*raw)
        .as_ref()
        .windows(5)
        .filter(|w| *w == b"%%EOF")
        .count();
    let d = parse_input(raw, false)?;
    let page_count = pages(&d).len();
    let mut javascript = 0usize;
    let mut launch_actions = 0usize;
    let mut external_uris = 0usize;
    let mut additional_actions = 0usize;
    let mut rich_media = 0usize;
    let mut xfa = false;
    let mut stack: Vec<&Object> = d.objects.values().collect();
    let mut work = 0usize;
    while let Some(o) = stack.pop() {
        work += 1;
        if work > 5_000_000 {
            break;
        }
        match o {
            Object::Array(a) => stack.extend(a.iter()),
            Object::Dictionary(x) => {
                if x.has(b"JS")
                    || x.has(b"JavaScript")
                    || x.get(b"S").and_then(Object::as_name).ok() == Some(b"JavaScript")
                {
                    javascript += 1;
                }
                if x.get(b"S").and_then(Object::as_name).ok() == Some(b"Launch") {
                    launch_actions += 1;
                }
                if x.has(b"URI") || x.get(b"S").and_then(Object::as_name).ok() == Some(b"URI") {
                    external_uris += 1;
                }
                if x.has(b"AA") {
                    additional_actions += 1;
                }
                if x.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"RichMedia")
                    || x.has(b"RichMediaContent")
                {
                    rich_media += 1;
                }
                if x.has(b"XFA") {
                    xfa = true;
                }
                stack.extend(x.iter().map(|(_, v)| v));
            }
            Object::Stream(s) => {
                let x = &s.dict;
                if x.has(b"JS") || x.has(b"JavaScript") {
                    javascript += 1;
                }
                if x.has(b"AA") {
                    additional_actions += 1;
                }
                if x.has(b"XFA") {
                    xfa = true;
                }
                stack.extend(x.iter().map(|(_, v)| v));
            }
            _ => {}
        }
    }
    let cat = d.catalog().ok();
    let open_action = cat.is_some_and(|c| c.has(b"OpenAction"));
    let acroform = cat.is_some_and(|c| c.has(b"AcroForm"));
    let xmp_metadata = cat.is_some_and(|c| c.has(b"Metadata"));
    let info_metadata = d.trailer.has(b"Info");
    let embedded_files = cat
        .and_then(|c| c.get(b"Names").ok())
        .and_then(|n| dict(&d, n).ok())
        .is_some_and(|n| n.has(b"EmbeddedFiles"));
    let is_signed = signed(&d);
    let is_encrypted = d.encryption_state.is_some();
    let risk_level = if javascript > 0 || launch_actions > 0 || rich_media > 0 || xfa {
        "high"
    } else if open_action || additional_actions > 0 || embedded_files {
        "medium"
    } else {
        "low"
    };
    println!(
        "{{\"pages\":{page_count},\"objects\":{},\"encrypted\":{is_encrypted},\"signed\":{is_signed},\"incremental_updates\":{},\"javascript\":{javascript},\"open_action\":{open_action},\"additional_actions\":{additional_actions},\"launch_actions\":{launch_actions},\"external_uris\":{external_uris},\"embedded_files\":{embedded_files},\"acroform\":{acroform},\"xfa\":{xfa},\"rich_media\":{rich_media},\"xmp_metadata\":{xmp_metadata},\"info_metadata\":{info_metadata},\"risk_level\":\"{risk_level}\"}}",
        d.objects.len(),
        eof_count.saturating_sub(1)
    );
    Ok(())
}

fn scrub(d: &mut Document) -> R<()> {
    // Strip Info dictionary and XMP metadata, active scripts, auto-actions, and embedded files.
    if let Some(id) = d
        .trailer
        .remove(b"Info")
        .and_then(|o| o.as_reference().ok())
    {
        d.objects.remove(&id);
    }
    if let Ok(names_obj) = d.catalog()?.get(b"Names").cloned() {
        if let Ok(mut names) = dict(d, &names_obj).cloned() {
            names.remove(b"JavaScript");
            names.remove(b"EmbeddedFiles");
            if names.is_empty() {
                d.catalog_mut()?.remove(b"Names");
            } else {
                d.catalog_mut()?.set("Names", names);
            }
        }
    }
    let cat = d.catalog_mut()?;
    for k in [
        b"Metadata".as_slice(),
        b"OpenAction",
        b"AA",
        b"JavaScript",
        b"JS",
    ] {
        cat.remove(k);
    }
    let all_pages = pages(d);
    for pid in all_pages {
        if let Ok(p) = d.get_dictionary_mut(pid) {
            p.remove(b"AA");
            p.remove(b"Metadata");
        }
        let annots = d
            .get_dictionary(pid)?
            .get(b"Annots")
            .ok()
            .and_then(|o| deref(d, o).ok())
            .and_then(|o| o.as_array().ok())
            .cloned();
        if let Some(refs) = annots {
            let mut safe = Vec::with_capacity(refs.len());
            for a in refs {
                let risky = dict(d, &a).ok().is_some_and(|ad| {
                    ad.has(b"AA")
                        || ad
                            .get(b"A")
                            .ok()
                            .and_then(|act| dict(d, act).ok())
                            .is_some_and(|act| {
                                matches!(
                                    act.get(b"S").and_then(Object::as_name).ok(),
                                    Some(b"JavaScript") | Some(b"Launch")
                                ) || act.has(b"JS")
                            })
                });
                if !risky {
                    safe.push(a);
                }
            }
            d.get_dictionary_mut(pid)?.set("Annots", safe);
        }
    }
    d.prune_objects();
    Ok(())
}

fn pdf_escape_literal(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() + 2);
    out.push(b'(');
    for b in s.bytes() {
        match b {
            b'(' | b')' | b'\\' => {
                out.push(b'\\');
                out.push(b);
            }
            0x20..=0x7e => out.push(b),
            _ => out.push(b' '),
        }
    }
    out.push(b')');
    out
}

fn watermark(d: &mut Document, text: &str, selection: &str) -> R<()> {
    if text.trim().is_empty() || text.len() > 200 {
        return err("watermark text must be 1–200 characters");
    }
    let ps = pages(d);
    let ids = select(selection, ps.len())?;
    let font_id = d.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica-Bold",
    });
    let escaped = pdf_escape_literal(text);
    for i in ids {
        let pid = ps[i - 1];
        let mb = inherited(d, pid, b"MediaBox")
            .and_then(|o| deref(d, &o).ok().cloned())
            .and_then(|o| o.as_array().ok().cloned())
            .unwrap_or_else(|| vec![0.into(), 0.into(), 612.into(), 792.into()]);
        let num = |idx: usize, fallback: f32| -> f32 {
            mb.get(idx)
                .and_then(|o| match o {
                    Object::Real(v) => Some(*v),
                    Object::Integer(v) => Some(*v as f32),
                    _ => None,
                })
                .filter(|v| v.is_finite())
                .unwrap_or(fallback)
        };
        let (x0, y0, x1, y1) = (num(0, 0.0), num(1, 0.0), num(2, 612.0), num(3, 792.0));
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let size = ((x1 - x0).abs().min((y1 - y0).abs()) * 0.075).clamp(18.0, 64.0);
        let approx_w = text.len() as f32 * size * 0.55;
        let tx = cx - approx_w * 0.35;
        let ty = cy - approx_w * 0.35;
        let mut res = inherited(d, pid, b"Resources")
            .and_then(|o| dict(d, &o).ok().cloned())
            .unwrap_or_default();
        let mut fonts = res
            .get(b"Font")
            .ok()
            .and_then(|o| dict(d, o).ok().cloned())
            .unwrap_or_default();
        fonts.set("ShunyaWM", font_id);
        res.set("Font", fonts);

        let mut ops = Vec::with_capacity(128 + escaped.len());
        ops.extend_from_slice(
            format!("Q\nq\n0.78 g\nBT\n/ShunyaWM {size:.2} Tf\n0.7071 0.7071 -0.7071 0.7071 {tx:.2} {ty:.2} Tm\n").as_bytes(),
        );
        ops.extend_from_slice(&escaped);
        ops.extend_from_slice(b" Tj\nET\nQ\n");

        let old = match d.get_dictionary(pid)?.get(b"Contents").ok().cloned() {
            Some(Object::Array(a)) => a,
            Some(o) => vec![o],
            None => Vec::new(),
        };
        let prefix = d.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
        let suffix = d.add_object(Stream::new(Dictionary::new(), ops));
        let mut contents = vec![Object::Reference(prefix)];
        contents.extend(old);
        contents.push(Object::Reference(suffix));
        let p = d.get_dictionary_mut(pid)?;
        p.set("Resources", res);
        p.set("Contents", contents);
    }
    Ok(())
}

fn crop(d: &mut Document, rect_spec: &str, selection: &str) -> R<()> {
    let vals: Vec<f32> = rect_spec
        .split(',')
        .map(|s| s.trim().parse::<f32>())
        .collect::<Result<_, _>>()
        .map_err(|_| "crop rect must be x0,y0,x1,y1")?;
    if vals.len() != 4
        || vals.iter().any(|v| !v.is_finite())
        || vals[2] <= vals[0]
        || vals[3] <= vals[1]
    {
        return err("crop rect must have finite x0 < x1 and y0 < y1");
    }
    let ps = pages(d);
    let ids = select(selection, ps.len())?;
    let box_obj = Object::Array(vals.into_iter().map(Object::Real).collect());
    for i in ids {
        d.get_dictionary_mut(ps[i - 1])?
            .set("CropBox", box_obj.clone());
    }
    Ok(())
}

fn signatures(path: &str) -> R<()> {
    let raw = map_input(path)?;
    let file_len = (*raw).as_ref().len() as i64;
    let d = parse_input(raw, false)?;
    let mut items = Vec::new();
    let mut seen_sigs = BTreeSet::new();
    for (&oid, o) in &d.objects {
        let Ok(x) = o.as_dict() else { continue };
        let (sig_oid, sig) = if x.has_type(b"Sig") {
            (Some(oid), Some(x))
        } else if x.get(b"FT").and_then(Object::as_name).ok() == Some(b"Sig") {
            match x.get(b"V").ok() {
                Some(Object::Reference(r)) => (Some(*r), d.get_dictionary(*r).ok()),
                Some(v) => (Some(oid), dict(&d, v).ok()),
                None => (None, None),
            }
        } else {
            (None, None)
        };
        let (Some(sig_oid), Some(sig)) = (sig_oid, sig) else {
            continue;
        };
        if !seen_sigs.insert(sig_oid) {
            continue;
        }
        let field = |k: &[u8]| {
            sig.get(k)
                .ok()
                .map(obj_text)
                .filter(|s| !s.is_empty())
                .map(|s| q(&s))
                .unwrap_or_else(|| "null".into())
        };
        let br: Option<Vec<i64>> = sig
            .get(b"ByteRange")
            .ok()
            .and_then(|v| deref(&d, v).ok())
            .and_then(|v| v.as_array().ok())
            .map(|a| a.iter().filter_map(|n| n.as_i64().ok()).collect())
            .filter(|v: &Vec<i64>| v.len() == 4);
        let covers_full_file = br
            .as_ref()
            .is_some_and(|v| v[0] == 0 && v[2] >= 0 && v[3] >= 0 && v[2] + v[3] == file_len);
        let br_json = br
            .as_ref()
            .map(|v| format!("[{},{},{},{}]", v[0], v[1], v[2], v[3]))
            .unwrap_or_else(|| "null".into());
        items.push(format!(
            "{{\"signer\":{},\"reason\":{},\"location\":{},\"date\":{},\"subfilter\":{},\"byte_range\":{br_json},\"covers_full_file\":{covers_full_file}}}",
            field(b"Name"),
            field(b"Reason"),
            field(b"Location"),
            field(b"M"),
            field(b"SubFilter"),
        ));
    }
    println!("[{}]", items.join(","));
    Ok(())
}

fn scrub_page_streams(
    d: &mut Document,
    pid: ObjectId,
    targets: &[String],
    case_sensitive: bool,
) -> R<usize> {
    if targets.is_empty() {
        return Ok(0);
    }
    let needles: Vec<String> = targets
        .iter()
        .map(|t| {
            if case_sensitive {
                t.clone()
            } else {
                t.to_lowercase()
            }
        })
        .filter(|t| !t.is_empty())
        .collect();
    if needles.is_empty() {
        return Ok(0);
    }
    let matches_any = |s: &str| -> bool {
        let hay = if case_sensitive {
            std::borrow::Cow::Borrowed(s)
        } else {
            std::borrow::Cow::Owned(s.to_lowercase())
        };
        needles.iter().any(|n| hay.contains(n.as_str()))
    };
    let content_refs: Vec<ObjectId> = match d.get_dictionary(pid)?.get(b"Contents").ok() {
        Some(Object::Reference(id)) => vec![*id],
        Some(Object::Array(arr)) => arr.iter().filter_map(|o| o.as_reference().ok()).collect(),
        _ => Vec::new(),
    };
    let mut scrubbed = 0usize;
    for sid in content_refs {
        let Ok(stream) = d.get_object_mut(sid).and_then(Object::as_stream_mut) else {
            continue;
        };
        let raw = stream
            .decompressed_content()
            .unwrap_or_else(|_| stream.content.clone());
        let Ok(mut content) = lopdf::content::Content::decode(&raw) else {
            continue;
        };
        let mut modified = false;
        for op in &mut content.operations {
            match op.operator.as_str() {
                "Tj" | "'" | "\"" => {
                    for operand in &mut op.operands {
                        if let Object::String(bytes, _) = operand {
                            let text = String::from_utf8_lossy(bytes);
                            if matches_any(&text) {
                                *bytes = vec![b' '; bytes.len().min(4)];
                                modified = true;
                                scrubbed += 1;
                            }
                        }
                    }
                }
                "TJ" => {
                    if let Some(Object::Array(arr)) = op.operands.first_mut() {
                        let mut joined = String::new();
                        for item in arr.iter() {
                            if let Object::String(bytes, _) = item {
                                joined.push_str(&String::from_utf8_lossy(bytes));
                            }
                        }
                        if matches_any(&joined) {
                            for item in arr.iter_mut() {
                                if let Object::String(bytes, _) = item {
                                    *bytes = vec![b' '; bytes.len().min(2)];
                                }
                            }
                            modified = true;
                            scrubbed += 1;
                        }
                    }
                }
                _ => {}
            }
        }
        if modified {
            if let Ok(encoded) = content.encode() {
                stream.set_plain_content(encoded);
                let _ = stream.compress();
            }
        }
    }
    Ok(scrubbed)
}

fn append_black_boxes(d: &mut Document, pid: ObjectId, boxes: &[[f32; 4]]) -> R<()> {
    if boxes.is_empty() {
        return Ok(());
    }
    let mut ops = String::from("Q\nq\n0 0 0 rg\n");
    for &[x0, y0, x1, y1] in boxes {
        let (w, h) = ((x1 - x0).max(1.0), (y1 - y0).max(1.0));
        use std::fmt::Write as _;
        let _ = writeln!(ops, "{x0:.2} {y0:.2} {w:.2} {h:.2} re f");
    }
    ops.push_str("Q\n");
    let old = match d.get_dictionary(pid)?.get(b"Contents").ok().cloned() {
        Some(Object::Array(a)) => a,
        Some(o) => vec![o],
        None => Vec::new(),
    };
    let prefix = d.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    let suffix = d.add_object(Stream::new(Dictionary::new(), ops.into_bytes()));
    let mut contents = vec![Object::Reference(prefix)];
    contents.extend(old);
    contents.push(Object::Reference(suffix));
    d.get_dictionary_mut(pid)?.set("Contents", contents);
    Ok(())
}

fn redact_text(input: &str, output: &str, query: &str, selection: &str) -> R<()> {
    if query.is_empty() {
        return err("redaction query cannot be empty");
    }
    let raw = fs::read(input)?;
    let parsed_pages = shunya_engine::parse(raw.clone()).map_err(|e| format!("parse: {e}"))?;
    let mut d = parse_input(Arc::new(raw), false)?;
    editable(&d)?;
    let ps = pages(&d);
    let ids = select(selection, ps.len())?;
    let needle = query.to_lowercase();
    let targets = vec![query.to_string()];
    for &i in &ids {
        let pid = ps[i - 1];
        let mut boxes = Vec::new();
        if let Some(ep) = parsed_pages.get(i - 1) {
            let h = ep.height;
            for r in &ep.runs {
                if r.text.to_lowercase().contains(&needle) {
                    let x0 = r.x.min(r.end) - 1.0;
                    let x1 = r.x.max(r.end) + 1.0;
                    let y_top = (r.y.min(r.end_y) - r.em).max(0.0);
                    let y_bot = r.y.max(r.end_y) + r.em * 0.25;
                    let pdf_y0 = (h - y_bot).max(0.0);
                    let pdf_y1 = (h - y_top).max(pdf_y0 + 2.0);
                    boxes.push([x0, pdf_y0, x1, pdf_y1]);
                }
            }
        }
        scrub_page_streams(&mut d, pid, &targets, false)?;
        append_black_boxes(&mut d, pid, &boxes)?;
    }
    save(&mut d, output)
}

fn redact_area(input: &str, output: &str, rect_spec: &str, selection: &str) -> R<()> {
    let vals: Vec<f32> = rect_spec
        .split(',')
        .map(|s| s.trim().parse::<f32>())
        .collect::<Result<_, _>>()
        .map_err(|_| "redact rect must be x0,y0,x1,y1")?;
    if vals.len() != 4
        || vals.iter().any(|v| !v.is_finite())
        || vals[2] <= vals[0]
        || vals[3] <= vals[1]
    {
        return err("redact rect must have finite x0 < x1 and y0 < y1");
    }
    let rect = [vals[0], vals[1], vals[2], vals[3]];
    let raw = fs::read(input)?;
    let parsed_pages = shunya_engine::parse(raw.clone()).map_err(|e| format!("parse: {e}"))?;
    let mut d = parse_input(Arc::new(raw), false)?;
    editable(&d)?;
    let ps = pages(&d);
    let ids = select(selection, ps.len())?;
    for &i in &ids {
        let pid = ps[i - 1];
        let mut overlapping = Vec::new();
        if let Some(ep) = parsed_pages.get(i - 1) {
            let h = ep.height;
            for r in &ep.runs {
                let rx0 = r.x.min(r.end);
                let rx1 = r.x.max(r.end);
                let ry0 = (h - r.y.max(r.end_y)).max(0.0);
                let ry1 = (h - (r.y.min(r.end_y) - r.em)).max(ry0);
                if rx1 >= rect[0] && rx0 <= rect[2] && ry1 >= rect[1] && ry0 <= rect[3] {
                    let t = r.text.trim();
                    if !t.is_empty() {
                        overlapping.push(t.to_string());
                    }
                }
            }
        }
        scrub_page_streams(&mut d, pid, &overlapping, true)?;
        redact_vectors_and_images(&mut d, pid, rect)?;
        // Remove any annotations whose Rect intersects the redaction box.
        if let Some(annots) = d
            .get_dictionary(pid)?
            .get(b"Annots")
            .ok()
            .and_then(|o| deref(&d, o).ok())
            .and_then(|o| o.as_array().ok())
            .cloned()
        {
            let mut keep = Vec::with_capacity(annots.len());
            for a in annots {
                let hits = dict(&d, &a)
                    .ok()
                    .and_then(|ad| ad.get(b"Rect").ok())
                    .and_then(|r| deref(&d, r).ok())
                    .and_then(|r| r.as_array().ok())
                    .filter(|arr| arr.len() == 4)
                    .is_some_and(|arr| {
                        let f = |idx: usize| match &arr[idx] {
                            Object::Real(v) => *v,
                            Object::Integer(v) => *v as f32,
                            _ => 0.0,
                        };
                        let (ax0, ay0, ax1, ay1) = (
                            f(0).min(f(2)),
                            f(1).min(f(3)),
                            f(0).max(f(2)),
                            f(1).max(f(3)),
                        );
                        ax1 >= rect[0] && ax0 <= rect[2] && ay1 >= rect[1] && ay0 <= rect[3]
                    });
                if !hits {
                    keep.push(a);
                }
            }
            d.get_dictionary_mut(pid)?.set("Annots", keep);
        }
        append_black_boxes(&mut d, pid, &[rect])?;
    }
    save(&mut d, output)
}

fn redact_vectors_and_images(d: &mut Document, pid: ObjectId, rect: [f32; 4]) -> R<()> {
    fn mul(m: [f32; 6], n: [f32; 6]) -> [f32; 6] {
        [
            m[0] * n[0] + m[2] * n[1],
            m[1] * n[0] + m[3] * n[1],
            m[0] * n[2] + m[2] * n[3],
            m[1] * n[2] + m[3] * n[3],
            m[0] * n[4] + m[2] * n[5] + m[4],
            m[1] * n[4] + m[3] * n[5] + m[5],
        ]
    }
    fn pt(m: [f32; 6], x: f32, y: f32) -> (f32, f32) {
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }
    fn num(o: &Object) -> Option<f32> {
        match o {
            Object::Real(v) if v.is_finite() => Some(*v),
            Object::Integer(v) => Some(*v as f32),
            _ => None,
        }
    }
    fn hits(a: [f32; 4], b: [f32; 4]) -> bool {
        a[2] >= b[0] && a[0] <= b[2] && a[3] >= b[1] && a[1] <= b[3]
    }

    // Collect page XObject image references by name.
    let xobjs: BTreeMap<Vec<u8>, ObjectId> = inherited(d, pid, b"Resources")
        .and_then(|r| dict(d, &r).ok().cloned())
        .and_then(|r| {
            r.get(b"XObject")
                .ok()
                .and_then(|x| dict(d, x).ok().cloned())
        })
        .map(|xd| {
            xd.iter()
                .filter_map(|(k, v)| v.as_reference().ok().map(|id| (k.clone(), id)))
                .collect()
        })
        .unwrap_or_default();

    let content_refs: Vec<ObjectId> = match d.get_dictionary(pid)?.get(b"Contents").ok() {
        Some(Object::Reference(id)) => vec![*id],
        Some(Object::Array(arr)) => arr.iter().filter_map(|o| o.as_reference().ok()).collect(),
        _ => Vec::new(),
    };

    let mut image_redactions: Vec<(ObjectId, [f32; 4])> = Vec::new();
    for sid in content_refs {
        let Ok(stream) = d.get_object_mut(sid).and_then(Object::as_stream_mut) else {
            continue;
        };
        let raw = stream
            .decompressed_content()
            .unwrap_or_else(|_| stream.content.clone());
        let Ok(content) = lopdf::content::Content::decode(&raw) else {
            continue;
        };
        let mut ctm = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0];
        let mut stack: Vec<[f32; 6]> = Vec::new();
        let mut new_ops = Vec::with_capacity(content.operations.len());
        let mut path_ops = Vec::new();
        let mut path_box: Option<[f32; 4]> = None;
        let mut modified = false;

        let extend_box = |b: &mut Option<[f32; 4]>, x: f32, y: f32| {
            *b = Some(match *b {
                Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
                None => [x, y, x, y],
            });
        };

        for op in content.operations {
            match op.operator.as_str() {
                "q" => {
                    stack.push(ctm);
                    new_ops.push(op);
                }
                "Q" => {
                    if let Some(prev) = stack.pop() {
                        ctm = prev;
                    }
                    new_ops.push(op);
                }
                "cm" if op.operands.len() == 6 => {
                    if let (Some(a), Some(b), Some(c), Some(dd), Some(e), Some(f)) = (
                        num(&op.operands[0]),
                        num(&op.operands[1]),
                        num(&op.operands[2]),
                        num(&op.operands[3]),
                        num(&op.operands[4]),
                        num(&op.operands[5]),
                    ) {
                        ctm = mul(ctm, [a, b, c, dd, e, f]);
                    }
                    new_ops.push(op);
                }
                "m" | "l" if op.operands.len() >= 2 => {
                    if let (Some(x), Some(y)) = (num(&op.operands[0]), num(&op.operands[1])) {
                        let (px, py) = pt(ctm, x, y);
                        extend_box(&mut path_box, px, py);
                    }
                    path_ops.push(op);
                }
                "re" if op.operands.len() >= 4 => {
                    if let (Some(x), Some(y), Some(w), Some(h)) = (
                        num(&op.operands[0]),
                        num(&op.operands[1]),
                        num(&op.operands[2]),
                        num(&op.operands[3]),
                    ) {
                        for (cx, cy) in [(x, y), (x + w, y), (x, y + h), (x + w, y + h)] {
                            let (px, py) = pt(ctm, cx, cy);
                            extend_box(&mut path_box, px, py);
                        }
                    }
                    path_ops.push(op);
                }
                "c" | "v" | "y" | "h" => {
                    let coords: Vec<f32> = op.operands.iter().filter_map(num).collect();
                    for pair in coords.chunks_exact(2) {
                        let (px, py) = pt(ctm, pair[0], pair[1]);
                        extend_box(&mut path_box, px, py);
                    }
                    path_ops.push(op);
                }
                "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n" => {
                    if path_box.is_some_and(|pb| hits(pb, rect)) && op.operator != "n" {
                        // Drop vector path intersecting the redaction rect!
                        path_ops.clear();
                        path_box = None;
                        modified = true;
                    } else {
                        new_ops.append(&mut path_ops);
                        new_ops.push(op);
                        path_box = None;
                    }
                }
                "Do" => {
                    if let Some(Object::Name(name)) = op.operands.first() {
                        if let Some(&img_id) = xobjs.get(name) {
                            let corners = [
                                pt(ctm, 0.0, 0.0),
                                pt(ctm, 1.0, 0.0),
                                pt(ctm, 0.0, 1.0),
                                pt(ctm, 1.0, 1.0),
                            ];
                            let ibox = [
                                corners.iter().map(|p| p.0).fold(f32::INFINITY, f32::min),
                                corners.iter().map(|p| p.1).fold(f32::INFINITY, f32::min),
                                corners
                                    .iter()
                                    .map(|p| p.0)
                                    .fold(f32::NEG_INFINITY, f32::max),
                                corners
                                    .iter()
                                    .map(|p| p.1)
                                    .fold(f32::NEG_INFINITY, f32::max),
                            ];
                            if hits(ibox, rect) {
                                // If fully covered, remove Do; otherwise schedule pixel zeroing.
                                if ibox[0] >= rect[0]
                                    && ibox[1] >= rect[1]
                                    && ibox[2] <= rect[2]
                                    && ibox[3] <= rect[3]
                                {
                                    modified = true;
                                    continue;
                                }
                                image_redactions.push((img_id, ibox));
                            }
                        }
                    }
                    new_ops.push(op);
                }
                _ => {
                    if !path_ops.is_empty() {
                        new_ops.append(&mut path_ops);
                        path_box = None;
                    }
                    new_ops.push(op);
                }
            }
        }
        if !path_ops.is_empty() {
            new_ops.append(&mut path_ops);
        }
        if modified {
            if let Ok(encoded) = (lopdf::content::Content {
                operations: new_ops,
            })
            .encode()
            {
                stream.set_plain_content(encoded);
                let _ = stream.compress();
            }
        }
    }

    // Zero out intersecting pixel sub-rectangles inside 8-bit RGB/Grayscale image XObjects.
    for (img_id, ibox) in image_redactions {
        let Ok(stream) = d.get_object_mut(img_id).and_then(Object::as_stream_mut) else {
            continue;
        };
        if stream.dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Image") {
            continue;
        }
        let Ok(w) = stream.dict.get(b"Width").and_then(Object::as_i64) else {
            continue;
        };
        let Ok(h) = stream.dict.get(b"Height").and_then(Object::as_i64) else {
            continue;
        };
        let bpc = stream
            .dict
            .get(b"BitsPerComponent")
            .and_then(Object::as_i64)
            .unwrap_or(8);
        if bpc != 8 || w <= 0 || h <= 0 || w * h > 40_000_000 {
            continue;
        }
        let bpp = match stream
            .dict
            .get(b"ColorSpace")
            .and_then(Object::as_name)
            .ok()
        {
            Some(b"DeviceRGB") => 3usize,
            Some(b"DeviceGray") => 1usize,
            Some(b"DeviceCMYK") => 4usize,
            _ => continue,
        };
        let Ok(mut pixels) = stream.decompressed_content() else {
            continue;
        };
        let (wu, hu) = (w as usize, h as usize);
        if pixels.len() < wu * hu * bpp {
            continue;
        }
        let iw = (ibox[2] - ibox[0]).max(1e-3);
        let ih = (ibox[3] - ibox[1]).max(1e-3);
        let u0 = ((rect[0] - ibox[0]) / iw).clamp(0.0, 1.0);
        let u1 = ((rect[2] - ibox[0]) / iw).clamp(0.0, 1.0);
        // Image rows are top-down while PDF y is bottom-up
        let v_top = (1.0 - (rect[3] - ibox[1]) / ih).clamp(0.0, 1.0);
        let v_bot = (1.0 - (rect[1] - ibox[1]) / ih).clamp(0.0, 1.0);
        let px0 = (u0 * w as f32).floor() as usize;
        let px1 = ((u1 * w as f32).ceil() as usize).min(wu);
        let py0 = (v_top * h as f32).floor() as usize;
        let py1 = ((v_bot * h as f32).ceil() as usize).min(hu);
        for py in py0..py1 {
            let row_start = (py * wu + px0) * bpp;
            let row_end = (py * wu + px1) * bpp;
            if row_end <= pixels.len() {
                pixels[row_start..row_end].fill(0);
            }
        }
        stream.set_plain_content(pixels);
        let _ = stream.compress();
    }
    Ok(())
}

fn sign_pdf(
    input: &str,
    output: &str,
    cert_path: &str,
    key_path: &str,
    reason: Option<&str>,
    location: Option<&str>,
) -> R<()> {
    let mut d = load(input)?;
    editable(&d)?;
    let first_page = *pages(&d).first().ok_or("no pages")?;

    const SIG_HEX_LEN: usize = 16384; // 8 KiB DER capacity
    let placeholder_hex = vec![b'0'; SIG_HEX_LEN];
    let br_placeholder = Object::Array(vec![
        Object::Integer(0),
        Object::Integer(1_000_000_000),
        Object::Integer(1_000_000_000),
        Object::Integer(1_000_000_000),
    ]);

    let mut sig_dict = dictionary! {
        "Type" => "Sig",
        "Filter" => "Adobe.PPKLite",
        "SubFilter" => "adbe.pkcs7.detached",
        "ByteRange" => br_placeholder,
        "Contents" => Object::String(vec![0u8; SIG_HEX_LEN / 2], lopdf::StringFormat::Hexadecimal),
    };
    if let Some(r) = reason {
        sig_dict.set("Reason", text_string(r));
    }
    if let Some(l) = location {
        sig_dict.set("Location", text_string(l));
    }
    let sig_id = d.add_object(sig_dict);
    let widget_id = d.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Widget",
        "FT" => "Sig",
        "Rect" => vec![0.into(), 0.into(), 0.into(), 0.into()],
        "T" => text_string("ShunyaSignature1"),
        "V" => sig_id,
        "P" => first_page,
        "F" => 132,
    });
    let mut annots = d
        .get_dictionary(first_page)?
        .get(b"Annots")
        .ok()
        .and_then(|o| deref(&d, o).ok())
        .and_then(|o| o.as_array().ok())
        .cloned()
        .unwrap_or_default();
    annots.push(Object::Reference(widget_id));
    d.get_dictionary_mut(first_page)?.set("Annots", annots);

    let mut acro = d
        .catalog()?
        .get(b"AcroForm")
        .ok()
        .and_then(|o| dict(&d, o).ok())
        .cloned()
        .unwrap_or_default();
    let mut fields = acro
        .get(b"Fields")
        .ok()
        .and_then(|o| deref(&d, o).ok())
        .and_then(|o| o.as_array().ok())
        .cloned()
        .unwrap_or_default();
    fields.push(Object::Reference(widget_id));
    acro.set("Fields", fields);
    acro.set("SigFlags", 3);
    d.catalog_mut()?.set("AcroForm", acro);

    clean_trailer(&mut d);
    let mut pdf_bytes = Vec::new();
    d.save_to(&mut pdf_bytes)?;

    let mut hex_needle = Vec::with_capacity(SIG_HEX_LEN + 2);
    hex_needle.push(b'<');
    hex_needle.extend_from_slice(&placeholder_hex);
    hex_needle.push(b'>');
    let contents_pos = pdf_bytes
        .windows(hex_needle.len())
        .position(|w| w == hex_needle.as_slice())
        .ok_or("failed to locate signature Contents placeholder")?;
    let contents_end = contents_pos + hex_needle.len();

    let br_needle = b"[0 1000000000 1000000000 1000000000]";
    let br_pos = pdf_bytes
        .windows(br_needle.len())
        .position(|w| w == br_needle.as_slice())
        .ok_or("failed to locate ByteRange placeholder")?;
    let tail_len = pdf_bytes.len() - contents_end;
    let br_real = format!("[0 {contents_pos} {contents_end} {tail_len}]");
    if br_real.len() > br_needle.len() {
        return err("ByteRange exceeded placeholder width");
    }
    pdf_bytes[br_pos..br_pos + br_real.len()].copy_from_slice(br_real.as_bytes());
    for b in &mut pdf_bytes[br_pos + br_real.len()..br_pos + br_needle.len()] {
        *b = b' ';
    }

    // Sign the exact ByteRange slices via OpenSSL CMS (PKCS#7 detached DER).
    let mut child = std::process::Command::new("openssl")
        .args([
            "cms", "-sign", "-binary", "-outform", "DER", "-md", "sha256", "-signer", cert_path,
            "-inkey", key_path,
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to run openssl: {e}"))?;
    {
        let stdin = child.stdin.as_mut().ok_or("stdin unavailable")?;
        stdin.write_all(&pdf_bytes[..contents_pos])?;
        stdin.write_all(&pdf_bytes[contents_end..])?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        return err(format!(
            "openssl cms -sign failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    if out.stdout.len() * 2 > SIG_HEX_LEN {
        return err("DER signature exceeds 8 KiB placeholder");
    }
    let mut hex_sig = Vec::with_capacity(out.stdout.len() * 2);
    for byte in &out.stdout {
        write!(&mut hex_sig, "{byte:02X}")?;
    }
    pdf_bytes[contents_pos + 1..contents_pos + 1 + hex_sig.len()].copy_from_slice(&hex_sig);

    publish(output, |f| {
        f.write_all(&pdf_bytes)?;
        Ok(())
    })
}

fn verify_signatures(path: &str, ca_file: Option<&str>) -> R<()> {
    let raw = map_input(path)?;
    let slice = (*raw).as_ref();
    let file_len = slice.len() as i64;
    let d = parse_input(raw.clone(), false)?;
    let mut items = Vec::new();
    let mut seen_sigs = BTreeSet::new();
    for (&oid, o) in &d.objects {
        let Ok(x) = o.as_dict() else { continue };
        let (sig_oid, sig) = if x.has_type(b"Sig") {
            (Some(oid), Some(x))
        } else if x.get(b"FT").and_then(Object::as_name).ok() == Some(b"Sig") {
            match x.get(b"V").ok() {
                Some(Object::Reference(r)) => (Some(*r), d.get_dictionary(*r).ok()),
                Some(v) => (Some(oid), dict(&d, v).ok()),
                None => (None, None),
            }
        } else {
            (None, None)
        };
        let (Some(sig_oid), Some(sig)) = (sig_oid, sig) else {
            continue;
        };
        if !seen_sigs.insert(sig_oid) {
            continue;
        }
        let field = |k: &[u8]| {
            sig.get(k)
                .ok()
                .map(obj_text)
                .filter(|s| !s.is_empty())
                .map(|s| q(&s))
                .unwrap_or_else(|| "null".into())
        };
        let br: Option<Vec<i64>> = sig
            .get(b"ByteRange")
            .ok()
            .and_then(|v| deref(&d, v).ok())
            .and_then(|v| v.as_array().ok())
            .map(|a| a.iter().filter_map(|n| n.as_i64().ok()).collect())
            .filter(|v: &Vec<i64>| v.len() == 4);
        let covers_full_file = br
            .as_ref()
            .is_some_and(|v| v[0] == 0 && v[2] >= 0 && v[3] >= 0 && v[2] + v[3] == file_len);
        let mut crypto_valid = false;
        let mut ca_verified = false;
        let mut detail = String::from("missing ByteRange or Contents");
        if let (Some(v), Ok(Object::String(der_padded, _))) = (br.as_ref(), sig.get(b"Contents")) {
            let (s0, l0, s1, l1) = (v[0] as usize, v[1] as usize, v[2] as usize, v[3] as usize);
            if s0 + l0 <= slice.len() && s1 + l1 <= slice.len() {
                // Trim trailing zero-padding from DER PKCS#7 blob.
                let mut der_len = der_padded.len();
                while der_len > 0 && der_padded[der_len - 1] == 0 {
                    der_len -= 1;
                }
                let stamp = format!("{}-{:016x}", std::process::id(), rand::random::<u64>());
                let tmp_dir = std::env::temp_dir();
                let sig_tmp = tmp_dir.join(format!("shunya-sig-{stamp}.der"));
                let data_tmp = tmp_dir.join(format!("shunya-data-{stamp}.bin"));
                let _ = fs::write(&sig_tmp, &der_padded[..der_len]);
                if let Ok(mut df) = fs::File::create(&data_tmp) {
                    let _ = df.write_all(&slice[s0..s0 + l0]);
                    let _ = df.write_all(&slice[s1..s1 + l1]);
                }
                let mut cmd = std::process::Command::new("openssl");
                cmd.args(["cms", "-verify", "-inform", "DER", "-binary", "-in"])
                    .arg(&sig_tmp)
                    .arg("-content")
                    .arg(&data_tmp)
                    .args(["-out", "/dev/null"]);
                if let Some(ca) = ca_file {
                    cmd.arg("-CAfile").arg(ca);
                } else {
                    cmd.arg("-noverify");
                }
                match cmd.output() {
                    Ok(out) if out.status.success() => {
                        crypto_valid = true;
                        ca_verified = ca_file.is_some();
                        detail = "CMS signature verified".into();
                    }
                    Ok(out) => {
                        detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    }
                    Err(e) => detail = format!("openssl error: {e}"),
                }
                let _ = fs::remove_file(&sig_tmp);
                let _ = fs::remove_file(&data_tmp);
            }
        }
        items.push(format!(
            "{{\"signer\":{},\"reason\":{},\"location\":{},\"date\":{},\"subfilter\":{},\"covers_full_file\":{covers_full_file},\"crypto_valid\":{crypto_valid},\"ca_verified\":{ca_verified},\"detail\":{}}}",
            field(b"Name"),
            field(b"Reason"),
            field(b"Location"),
            field(b"M"),
            field(b"SubFilter"),
            q(&detail),
        ));
    }
    println!("[{}]", items.join(","));
    Ok(())
}

fn xfa_extract(d: &Document) -> R<()> {
    let mut packets = Vec::new();
    if let Ok(acro_obj) = d.catalog()?.get(b"AcroForm") {
        if let Ok(acro) = dict(d, acro_obj) {
            if let Ok(xfa_obj) = acro.get(b"XFA") {
                match deref(d, xfa_obj)? {
                    Object::Stream(s) => {
                        let bytes = s
                            .decompressed_content()
                            .unwrap_or_else(|_| s.content.clone());
                        packets.push((
                            String::from("xfa"),
                            String::from_utf8_lossy(&bytes).into_owned(),
                        ));
                    }
                    Object::Array(arr) => {
                        for pair in arr.chunks_exact(2) {
                            let name = obj_text(&pair[0]);
                            if let Ok(Object::Stream(s)) = deref(d, &pair[1]) {
                                let bytes = s
                                    .decompressed_content()
                                    .unwrap_or_else(|_| s.content.clone());
                                packets.push((name, String::from_utf8_lossy(&bytes).into_owned()));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let json_items: Vec<String> = packets
        .iter()
        .map(|(n, xml)| format!("{{\"name\":{},\"xml\":{}}}", q(n), q(xml)))
        .collect();
    println!("[{}]", json_items.join(","));
    Ok(())
}

fn dedup_and_compress(d: &mut Document) -> R<usize> {
    d.prune_objects();
    d.compress();
    // Deduplicate identical indirect streams via (len, crc32, exact bytes).
    let mut canonical: BTreeMap<(usize, u32), Vec<(ObjectId, Vec<u8>)>> = BTreeMap::new();
    let mut remap: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
    let ids: Vec<ObjectId> = d.objects.keys().copied().collect();
    for id in ids {
        let Some(Object::Stream(s)) = d.objects.get(&id) else {
            continue;
        };
        if s.dict.has_type(b"ObjStm") || s.dict.has_type(b"XRef") || s.content.is_empty() {
            continue;
        }
        let key = (s.content.len(), crc32fast::hash(&s.content));
        let bucket = canonical.entry(key).or_default();
        if let Some((canon_id, _)) = bucket.iter().find(|(cid, bytes)| {
            bytes == &s.content
                && d.objects
                    .get(cid)
                    .and_then(|o| o.as_stream().ok())
                    .is_some_and(|cs| cs.dict == s.dict)
        }) {
            remap.insert(id, *canon_id);
        } else {
            bucket.push((id, s.content.clone()));
        }
    }
    let deduped = remap.len();
    if !remap.is_empty() {
        let mut stack_roots: Vec<ObjectId> = d.objects.keys().copied().collect();
        for id in stack_roots.drain(..) {
            if let Some(obj) = d.objects.get_mut(&id) {
                let mut stack = vec![obj];
                while let Some(cur) = stack.pop() {
                    match cur {
                        Object::Reference(r) => {
                            if let Some(&target) = remap.get(r) {
                                *r = target;
                            }
                        }
                        Object::Array(a) => stack.extend(a.iter_mut()),
                        Object::Dictionary(dict) => stack.extend(dict.iter_mut().map(|(_, v)| v)),
                        Object::Stream(st) => stack.extend(st.dict.iter_mut().map(|(_, v)| v)),
                        _ => {}
                    }
                }
            }
        }
        for dup_id in remap.keys() {
            d.objects.remove(dup_id);
        }
    }
    d.prune_objects();
    Ok(deduped)
}

fn from_markdown(input_md: &str, output_pdf: &str) -> R<()> {
    let text = fs::read_to_string(input_md)?;
    let mut d = Document::with_version("1.7");
    let pages_id = d.new_object_id();
    let f_reg =
        d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
    let f_bold =
        d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica-Bold"});
    let f_mono =
        d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Courier"});
    let resources = d.add_object(dictionary! {
        "Font" => dictionary! {"F1" => f_reg, "F2" => f_bold, "F3" => f_mono}
    });

    let mut page_ops: Vec<Vec<u8>> = vec![Vec::new()];
    let mut y = 740.0f32;
    let margin_x = 54.0f32;
    let min_y = 60.0f32;
    let mut in_code = false;

    let ensure_space = |y: &mut f32, ops: &mut Vec<Vec<u8>>, need: f32| {
        if *y - need < min_y {
            ops.push(Vec::new());
            *y = 740.0;
        }
    };

    for raw_line in text.lines() {
        let trimmed = raw_line.trim_end();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            y -= 6.0;
            continue;
        }
        if in_code {
            ensure_space(&mut y, &mut page_ops, 13.0);
            let cur = page_ops.last_mut().unwrap();
            let esc = pdf_escape_literal(trimmed);
            write!(cur, "BT /F3 9.5 Tf {margin_x:.1} {y:.1} Td ")?;
            cur.extend_from_slice(&esc);
            cur.extend_from_slice(b" Tj ET\n");
            y -= 13.0;
            continue;
        }
        if trimmed.is_empty() {
            y -= 8.0;
            continue;
        }
        if trimmed == "---" || trimmed == "***" {
            ensure_space(&mut y, &mut page_ops, 14.0);
            let cur = page_ops.last_mut().unwrap();
            writeln!(
                cur,
                "q 0.75 G 0.7 w {margin_x:.1} {y:.1} m 558.0 {y:.1} l S Q"
            )?;
            y -= 14.0;
            continue;
        }
        let (font, size, leading, content, indent) = if let Some(h) = trimmed.strip_prefix("### ") {
            ("F2", 13.0f32, 18.0f32, h, 0.0f32)
        } else if let Some(h) = trimmed.strip_prefix("## ") {
            ("F2", 16.0, 22.0, h, 0.0)
        } else if let Some(h) = trimmed.strip_prefix("# ") {
            ("F2", 20.0, 28.0, h, 0.0)
        } else if let Some(b) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            ("F1", 11.0, 15.5, b, 14.0)
        } else {
            ("F1", 11.0, 15.5, trimmed, 0.0)
        };
        let max_chars = ((504.0 - indent) / (size * 0.52)).max(20.0) as usize;
        let words: Vec<&str> = content.split_whitespace().collect();
        let mut line_buf = String::new();
        let mut first_line = true;
        for w in words {
            if !line_buf.is_empty() && line_buf.len() + 1 + w.len() > max_chars {
                ensure_space(&mut y, &mut page_ops, leading);
                let cur = page_ops.last_mut().unwrap();
                let prefix = if indent > 0.0 && first_line { "- " } else { "" };
                let esc = pdf_escape_literal(&format!("{prefix}{line_buf}"));
                let x = margin_x
                    + if first_line {
                        indent - (if indent > 0.0 { 10.0 } else { 0.0 })
                    } else {
                        indent
                    };
                write!(cur, "BT /{font} {size:.1} Tf {x:.1} {y:.1} Td ")?;
                cur.extend_from_slice(&esc);
                cur.extend_from_slice(b" Tj ET\n");
                y -= leading;
                line_buf.clear();
                first_line = false;
            }
            if !line_buf.is_empty() {
                line_buf.push(' ');
            }
            line_buf.push_str(w);
        }
        if !line_buf.is_empty() {
            ensure_space(&mut y, &mut page_ops, leading);
            let cur = page_ops.last_mut().unwrap();
            let prefix = if indent > 0.0 && first_line { "- " } else { "" };
            let esc = pdf_escape_literal(&format!("{prefix}{line_buf}"));
            let x = margin_x
                + if first_line {
                    indent - (if indent > 0.0 { 10.0 } else { 0.0 })
                } else {
                    indent
                };
            write!(cur, "BT /{font} {size:.1} Tf {x:.1} {y:.1} Td ")?;
            cur.extend_from_slice(&esc);
            cur.extend_from_slice(b" Tj ET\n");
            y -= leading;
        }
    }

    let total = page_ops.len();
    let mut kids = Vec::with_capacity(total);
    for (idx, mut ops) in page_ops.into_iter().enumerate() {
        let footer = format!("Page {} of {total}", idx + 1);
        let esc = pdf_escape_literal(&footer);
        write!(ops, "q 0.45 g BT /F1 9 Tf 275 28 Td ")?;
        ops.extend_from_slice(&esc);
        ops.extend_from_slice(b" Tj ET Q\n");
        let mut st = Stream::new(Dictionary::new(), ops);
        let _ = st.compress();
        let cid = d.add_object(st);
        let pid = d.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => resources,
            "Contents" => cid,
        });
        kids.push(Object::Reference(pid));
    }
    d.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {"Type"=>"Pages","Count"=>total as i64,"Kids"=>kids}),
    );
    let catalog_id = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages_id});
    d.trailer.set("Root", catalog_id);
    save(&mut d, output_pdf)
}

fn parse_jpeg_info(bytes: &[u8]) -> Option<(u16, u16, u8)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2;
    while i + 4 < bytes.len() {
        if bytes[i] != 0xFF {
            i += 1;
            continue;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let marker = bytes[i];
        i += 1;
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if i + 2 > bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if matches!(marker, 0xC0 | 0xC1 | 0xC2) && i + 8 <= bytes.len() {
            let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]);
            let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]);
            let comps = bytes[i + 7];
            return Some((w, h, comps));
        }
        if seg_len < 2 || i + seg_len > bytes.len() {
            break;
        }
        i += seg_len;
    }
    None
}

fn from_images(output_pdf: &str, images: &[String]) -> R<()> {
    if images.is_empty() {
        return err("from-images needs at least one JPEG image");
    }
    let mut d = Document::with_version("1.7");
    let pages_id = d.new_object_id();
    let mut kids = Vec::with_capacity(images.len());
    for img_path in images {
        let bytes = fs::read(img_path)?;
        let (w, h, comps) = parse_jpeg_info(&bytes)
            .ok_or_else(|| format!("unsupported or invalid JPEG: {img_path}"))?;
        let cs = match comps {
            1 => "DeviceGray",
            4 => "DeviceCMYK",
            _ => "DeviceRGB",
        };
        let img_dict = dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => w as i64,
            "Height" => h as i64,
            "ColorSpace" => cs,
            "BitsPerComponent" => 8,
            "Filter" => "DCTDecode",
        };
        let img_id = d.add_object(Stream::new(img_dict, bytes));
        let ops = format!("q {w} 0 0 {h} 0 0 cm /Im0 Do Q\n").into_bytes();
        let cid = d.add_object(Stream::new(Dictionary::new(), ops));
        let pid = d.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), (w as i64).into(), (h as i64).into()],
            "Resources" => dictionary! {"XObject" => dictionary! {"Im0" => img_id}},
            "Contents" => cid,
        });
        kids.push(Object::Reference(pid));
    }
    d.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {"Type"=>"Pages","Count"=>kids.len() as i64,"Kids"=>kids}),
    );
    let catalog_id = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages_id});
    d.trailer.set("Root", catalog_id);
    save(&mut d, output_pdf)
}

const HELP: &str = concat!(
    "ShunyaPDF toolkit ",
    env!("CARGO_PKG_VERSION"),
    "\nUsage:\n",
    "  merge [--flatten-forms] OUT.pdf IN.pdf IN2.pdf ...\n",
    "  split IN.pdf NEW_DIRECTORY [pages-per-file]\n",
    "  pages IN.pdf OUT.pdf 3,1-2,end\n",
    "  delete IN.pdf OUT.pdf 2-4\n",
    "  rotate IN.pdf OUT.pdf 90 [all|page-spec]\n",
    "  crop IN.pdf OUT.pdf x0,y0,x1,y1 [all|page-spec]\n",
    "  watermark IN.pdf OUT.pdf TEXT [all|page-spec]\n",
    "  redact IN.pdf OUT.pdf x0,y0,x1,y1 [all|page-spec] (text + vector + image-pixel + visual redaction)\n",
    "  redact-text IN.pdf OUT.pdf TEXT [all|page-spec] (erase matching text + black box)\n",
    "  scrub IN.pdf OUT.pdf (strip metadata, XMP, JS, auto-actions, embedded files)\n",
    "  audit IN.pdf (JSON security & privacy report)\n",
    "  signatures IN.pdf (JSON digital signature & ByteRange coverage report)\n",
    "  sign IN.pdf OUT.pdf CERT.pem KEY.pem [REASON] [LOCATION] (PKCS#7 detached signature)\n",
    "  verify-signatures IN.pdf [CA.pem] (cryptographic CMS/PKCS#7 verification)\n",
    "  xfa IN.pdf (extract XFA XML form packets as JSON)\n",
    "  from-markdown IN.md OUT.pdf (create multi-page PDF from Markdown)\n",
    "  from-images OUT.pdf IMG1.jpg [IMG2.jpg ...] (create PDF from JPEG images)\n",
    "  compress IN.pdf OUT.pdf (stream deduplication + Flate + object pruning)\n",
    "  images IN.pdf NEW_DIRECTORY\n",
    "  metadata IN.pdf\n",
    "  metadata-set IN.pdf OUT.pdf Title=Value ...\n",
    "  bookmarks IN.pdf\n",
    "  bookmark-add IN.pdf OUT.pdf PAGE TITLE\n",
    "  links IN.pdf\n",
    "  link-add IN.pdf OUT.pdf PAGE x0,y0,x1,y1 URL|page:N\n",
    "  forms IN.pdf\n",
    "  fill IN.pdf OUT.pdf name=value ...\n",
    "  flatten IN.pdf OUT.pdf\n",
    "  encrypt IN.pdf OUT.pdf (AES-256; env SHUNYA_PDF_NEW_PASSWORD, SHUNYA_PDF_OWNER_PASSWORD)\n",
    "  decrypt IN.pdf OUT.pdf (env SHUNYA_PDF_PASSWORD)\n",
    "  repair IN.pdf OUT.pdf (bounded classic xref recovery; uncertain)\n",
    "Rendering: bin/shunya_render IN.pdf NEW_DIRECTORY [dpi=150] [all|page-spec]\n",
    "Outputs must be new paths. Passwords are supplied only by environment variables."
);
fn main() -> R<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.is_empty() || a[0] == "--help" {
        println!("{HELP}");
        return Ok(());
    }
    if a[0] == "--version" {
        println!("shunya_tool {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let arg = |i: usize| -> R<&str> {
        Ok(a.get(i)
            .map(String::as_str)
            .ok_or("missing argument; see --help")?)
    };
    match a[0].as_str() {
        "audit" => audit(arg(1)?)?,
        "signatures" => signatures(arg(1)?)?,
        "verify-signatures" => verify_signatures(arg(1)?, a.get(2).map(String::as_str))?,
        "sign" => sign_pdf(
            arg(1)?,
            arg(2)?,
            arg(3)?,
            arg(4)?,
            a.get(5).map(String::as_str),
            a.get(6).map(String::as_str),
        )?,
        "xfa" => {
            let d = load(arg(1)?)?;
            xfa_extract(&d)?;
        }
        "from-markdown" => from_markdown(arg(1)?, arg(2)?)?,
        "from-images" => {
            if a.len() < 3 {
                return err("from-images needs OUT.pdf and at least one JPEG");
            }
            from_images(arg(1)?, &a[2..])?;
        }
        "redact-text" => redact_text(
            arg(1)?,
            arg(2)?,
            arg(3)?,
            a.get(4).map(String::as_str).unwrap_or("all"),
        )?,
        "redact" => redact_area(
            arg(1)?,
            arg(2)?,
            arg(3)?,
            a.get(4).map(String::as_str).unwrap_or("all"),
        )?,
        "merge" => {
            let (flatten_forms, out_idx, in_start) =
                if a.get(1).map(String::as_str) == Some("--flatten-forms") {
                    (true, 2, 3)
                } else {
                    (false, 1, 2)
                };
            if a.len() < in_start + 2 {
                return err("merge needs >=2 inputs");
            }
            let mut d = if flatten_forms {
                let mut temp_files = Vec::new();
                let mut inputs = Vec::new();
                let stamp = format!("{}-{:016x}", std::process::id(), rand::random::<u64>());
                for (idx, p) in a[in_start..].iter().enumerate() {
                    let mut src = load(p)?;
                    if src.catalog()?.has(b"AcroForm") {
                        editable(&src)?;
                        flatten(&mut src)?;
                        let tmp =
                            std::env::temp_dir().join(format!("shunya-flat-{stamp}-{idx}.pdf"));
                        let tmp_s = tmp.to_string_lossy().into_owned();
                        save(&mut src, &tmp_s)?;
                        temp_files.push(tmp);
                        inputs.push(tmp_s);
                    } else {
                        inputs.push(p.clone());
                    }
                }
                let res = merge(&inputs);
                for f in temp_files {
                    let _ = fs::remove_file(f);
                }
                res?
            } else {
                merge(&a[in_start..])?
            };
            save(&mut d, arg(out_idx)?)?;
        }
        "split" => {
            let d = load_mode(arg(1)?, true)?;
            check_plain(&d)?;
            let dir = arg(2)?;
            let step: usize = a.get(3).map(|x| x.parse()).transpose()?.unwrap_or(1);
            if step == 0 {
                return err("pages per file must be positive");
            }
            fs::create_dir(dir)?;
            let all = pages(&d);
            let n = all.len();
            let labels = page_labels(&d, n)?;
            let names = named_destinations(&d)?;
            let mut i = 1;
            while i <= n {
                let end = i.saturating_add(step - 1).min(n);
                let indices: Vec<usize> = (i..=end).collect();
                let mut part = if let Some(part) =
                    split_subset(&d, &all[i - 1..end], &indices, labels.as_deref(), &names)?
                {
                    part
                } else {
                    let mut part = d.clone();
                    reorder_validated(&mut part, &indices, &all)?;
                    part
                };
                save(
                    &mut part,
                    &Path::new(dir)
                        .join(format!("pages-{i:04}-{end:04}.pdf"))
                        .to_string_lossy(),
                )?;
                i = end + 1;
            }
        }
        "repair" => {
            let data = fs::read(arg(1)?)?;
            let mut d = match Document::load_mem(&data) {
                Ok(d) => d,
                Err(_) => Document::load_mem_repair(&data)?,
            };
            if d.is_encrypted() {
                return err("repair of encrypted PDF refused");
            }
            editable(&d)?;
            if pages(&d).is_empty() {
                return err("repair found no pages");
            }
            save(&mut d, arg(2)?)?;
            eprintln!("warning: repaired output is uncertain; inspect all pages");
        }
        "metadata" | "bookmarks" | "links" | "forms" | "images" => {
            let d = load(arg(1)?)?;
            match a[0].as_str() {
                "metadata" => metadata(&d)?,
                "bookmarks" => bookmarks(&d)?,
                "links" => links(&d)?,
                "forms" => forms(&d)?,
                _ => images(&d, arg(2)?)?,
            }
        }
        "rotate" => rotate_file(
            arg(1)?,
            arg(2)?,
            a.get(4).map(String::as_str).unwrap_or("all"),
            arg(3)?.parse()?,
        )?,
        "pages" | "delete" | "compress" | "metadata-set" | "bookmark-add" | "link-add" | "fill"
        | "flatten" | "encrypt" | "decrypt" | "scrub" | "watermark" | "crop" => {
            let mut d = load(arg(1)?)?;
            if a[0] == "decrypt" {
                validate_tree(&d)?;
                if signed(&d) {
                    return err("signed PDF: rewriting would invalidate its signature");
                }
            } else {
                editable(&d)?;
            }
            let output = arg(2)?;
            match a[0].as_str() {
                "scrub" => scrub(&mut d)?,
                "watermark" => watermark(
                    &mut d,
                    arg(3)?,
                    a.get(4).map(String::as_str).unwrap_or("all"),
                )?,
                "crop" => crop(
                    &mut d,
                    arg(3)?,
                    a.get(4).map(String::as_str).unwrap_or("all"),
                )?,
                "pages" => {
                    let s = select(arg(3)?, pages(&d).len())?;
                    reorder(&mut d, &s)?;
                }
                "delete" => {
                    let n = pages(&d).len();
                    let drop: BTreeSet<_> = select(arg(3)?, n)?.into_iter().collect();
                    let s = (1..=n).filter(|i| !drop.contains(i)).collect::<Vec<_>>();
                    if s.is_empty() {
                        return err("cannot delete every page");
                    }
                    reorder(&mut d, &s)?;
                }
                "compress" => {
                    let deduped = dedup_and_compress(&mut d)?;
                    eprintln!("compressed: deduplicated {deduped} identical stream(s)");
                }
                "metadata-set" => {
                    if a.len() < 4 {
                        return err("missing metadata values");
                    }
                    set_metadata(&mut d, &a[3..])?;
                }
                "bookmark-add" => add_bookmark(&mut d, arg(3)?.parse()?, arg(4)?)?,
                "link-add" => add_link(&mut d, arg(3)?.parse()?, arg(4)?, arg(5)?)?,
                "fill" => {
                    if a.len() < 4 {
                        return err("missing field values");
                    }
                    fill(&mut d, &a[3..])?;
                }
                "flatten" => flatten(&mut d)?,
                "encrypt" => encrypt(&mut d)?,
                "decrypt" => {}
                _ => unreachable!(),
            }
            save(&mut d, output)?;
        }
        _ => return err("unknown command; see --help"),
    }
    Ok(())
}
