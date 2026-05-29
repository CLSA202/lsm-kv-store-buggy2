/*!
C-compatible FFI so a test harness can call the store without Rust.

```c
void* store = lsmkv_open("/tmp/mydb");
lsmkv_put(store, "hello", 5, "world", 5);
char buf[256]; size_t len = 256;
int ok = lsmkv_get(store, "hello", 5, buf, &len);
lsmkv_close(store);
```
*/

use std::ffi::c_void;
use std::slice;
use crate::store::Store;

/// Open a store. Returns an opaque pointer, or NULL on error.
#[no_mangle]
pub extern "C" fn lsmkv_open(path: *const u8, path_len: usize) -> *mut c_void {
    let path_bytes = unsafe { slice::from_raw_parts(path, path_len) };
    let path_str = match std::str::from_utf8(path_bytes) {
        Ok(s) => s,
        Err(_) => return std::ptr::null_mut(),
    };
    match Store::open(path_str) {
        Ok(store) => Box::into_raw(Box::new(store)) as *mut c_void,
        Err(_) => std::ptr::null_mut(),
    }
}

/// Put a key-value pair. Returns 0 on success, -1 on error.
#[no_mangle]
pub extern "C" fn lsmkv_put(
    handle: *mut c_void,
    key: *const u8, key_len: usize,
    value: *const u8, value_len: usize,
) -> i32 {
    if handle.is_null() { return -1; }
    let store = unsafe { &*(handle as *const Store) };
    let k = unsafe { slice::from_raw_parts(key, key_len) };
    let v = unsafe { slice::from_raw_parts(value, value_len) };
    match store.put(k, v) {
        Ok(_) => 0,
        Err(_) => -1,
    }
}

/// Get a value. Writes into `out_buf` up to `*out_len` bytes. Sets `*out_len` to actual length.
/// Returns 0 on success, 1 if not found, -1 on error.
#[no_mangle]
pub extern "C" fn lsmkv_get(
    handle: *mut c_void,
    key: *const u8, key_len: usize,
    out_buf: *mut u8, out_len: *mut usize,
) -> i32 {
    if handle.is_null() { return -1; }
    let store = unsafe { &*(handle as *const Store) };
    let k = unsafe { slice::from_raw_parts(key, key_len) };
    match store.get(k) {
        Ok(Some(v)) => {
            let cap = unsafe { *out_len };
            let copy_len = v.len().min(cap);
            unsafe {
                std::ptr::copy_nonoverlapping(v.as_ptr(), out_buf, copy_len);
                *out_len = v.len();
            }
            0
        }
        Ok(None) => 1,
        Err(_) => -1,
    }
}

/// Delete a key. Returns 0 on success, -1 on error.
#[no_mangle]
pub extern "C" fn lsmkv_delete(
    handle: *mut c_void,
    key: *const u8, key_len: usize,
) -> i32 {
    if handle.is_null() { return -1; }
    let store = unsafe { &*(handle as *const Store) };
    let k = unsafe { slice::from_raw_parts(key, key_len) };
    match store.delete(k) {
        Ok(_) => 0,
        Err(_) => -1,
    }
}

/// Close/free the store.
#[no_mangle]
pub extern "C" fn lsmkv_close(handle: *mut c_void) {
    if !handle.is_null() {
        unsafe { drop(Box::from_raw(handle as *mut Store)) };
    }
}
