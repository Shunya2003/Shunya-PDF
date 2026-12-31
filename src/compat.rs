use std::{
    ffi::{c_char, c_void, CStr, CString},
    path::Path,
};
type H = *mut c_void;
extern "C" {
    fn read_compat(
        p: *const c_char,
        ctx: H,
        send: unsafe extern "C" fn(H, *const u8, usize),
        err: *mut c_char,
    ) -> i32;
}
unsafe extern "C" fn send(ctx: H, data: *const u8, n: usize) {
    let target = &mut *(ctx as *mut Vec<String>);
    let value = if n == 0 {
        String::new()
    } else {
        String::from_utf8_lossy(std::slice::from_raw_parts(data, n)).into_owned()
    };
    target.push(value)
}
pub fn read(path: &Path) -> Result<Vec<String>, String> {
    let file = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
    let mut pages = Vec::<String>::new();
    let mut err = [0; 512];
    if unsafe {
        read_compat(
            file.as_ptr(),
            &mut pages as *mut Vec<String> as H,
            send,
            err.as_mut_ptr(),
        )
    } == 0
    {
        return Err(unsafe { CStr::from_ptr(err.as_ptr()) }
            .to_string_lossy()
            .into_owned());
    }
    Ok(pages)
}
