//! A document owns all page strings. The Python side copies only requested strings.
use std::{
    ffi::{c_char, CStr},
    panic::catch_unwind,
    path::Path,
    ptr,
};
struct Doc(Vec<String>);
fn open(path: &Path, mode: u32) -> Result<Doc, String> {
    #[cfg(feature = "compat")]
    if mode == 2 {
        return crate::compat::read(path).map(Doc);
    }
    if mode > 1 && mode != 3 {
        return Err("Backend unavailable. Build with the compat feature.".into());
    }
    let mut index = 0;
    let pages = crate::parse_map_layout(
        std::fs::read(path).map_err(|e| e.to_string())?,
        mode != 0,
        |p| {
            index += 1;
            match mode {
                1 => p.markdown(),
                3 => p.json(index),
                _ => p.text(),
            }
        },
    )?;
    Ok(Doc(pages))
}
#[no_mangle]
unsafe extern "C" fn shunya_open(
    path: *const c_char,
    mode: u32,
    count: *mut usize,
    error: *mut u8,
    cap: usize,
) -> *mut Doc {
    let result = catch_unwind(|| {
        let p = CStr::from_ptr(path);
        #[cfg(unix)]
        let path = {
            use std::os::unix::ffi::OsStrExt;
            Path::new(std::ffi::OsStr::from_bytes(p.to_bytes()))
        };
        #[cfg(not(unix))]
        let path = Path::new(p.to_str().map_err(|_| "Invalid path")?);
        open(path, mode)
    })
    .unwrap_or_else(|_| Err("Rust extraction panicked".into()));
    match result {
        Ok(doc) => {
            *count = doc.0.len();
            Box::into_raw(Box::new(doc))
        }
        Err(msg) => {
            if cap > 0 {
                let len = msg.len().min(cap - 1);
                ptr::copy_nonoverlapping(msg.as_ptr(), error, len);
                *error.add(len) = 0;
            }
            ptr::null_mut()
        }
    }
}
#[no_mangle]
unsafe extern "C" fn shunya_page(doc: *const Doc, i: usize, n: *mut usize) -> *const u8 {
    match (&*doc).0.get(i) {
        Some(text) => {
            *n = text.len();
            text.as_ptr()
        }
        None => ptr::null(),
    }
}
#[no_mangle]
unsafe extern "C" fn shunya_drop(doc: *mut Doc) {
    if !doc.is_null() {
        drop(Box::from_raw(doc))
    }
}
