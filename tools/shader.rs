use std::{
    env,
    ffi::{CStr, c_char, c_void},
    fs,
    path::Path,
    ptr::{null, null_mut},
    slice,
};

const OPTIMIZED: u32 = 1 << 15;

#[repr(C)]
struct BlobTable {
    unknown: [usize; 3],
    start: unsafe extern "system" fn(Blob) -> *const u8,
    size: unsafe extern "system" fn(Blob) -> usize,
}
type Blob = *mut *const BlobTable;

#[link(name = "d3dcompiler_47.dll", kind = "raw-dylib", modifiers = "+verbatim")]
unsafe extern "system" {
    fn D3DCompile(text: *const c_void, size: usize, name: *const c_char, defines: *const c_void, include: *const c_void, entry: *const c_char, target: *const c_char, how: u32, effects: u32, code: *mut Blob, errors: *mut Blob) -> i32;
}

fn bytes(b: Blob) -> Vec<u8> {
    if b.is_null() {
        return vec![];
    }
    unsafe { slice::from_raw_parts(((**b).start)(b), ((**b).size)(b)).to_vec() }
}

pub fn put(file: &str, entry: &CStr, target: &CStr) {
    println!("cargo:rerun-if-changed={file}");
    println!("cargo:rerun-if-changed=tools/shader.rs");
    let text = fs::read(file).unwrap();
    let (mut code, mut errors) = (null_mut(), null_mut());
    let result = unsafe { D3DCompile(text.as_ptr().cast(), text.len(), null(), null(), null(), entry.as_ptr(), target.as_ptr(), OPTIMIZED, 0, &mut code, &mut errors) };
    assert!(result >= 0, "{file}: {}", String::from_utf8_lossy(&bytes(errors)));
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join(format!("{}.cso", entry.to_str().unwrap())), bytes(code)).unwrap();
}
