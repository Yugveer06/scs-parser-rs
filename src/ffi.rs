use std::ffi::c_void;

#[repr(C)]
pub struct LibdeflateGdeflateDecompressor {
    _unused: [u8; 0],
}

#[repr(C)]
pub struct LibdeflateDecompressor {
    _unused: [u8; 0],
}

#[repr(C)]
pub struct LibdeflateGdeflateInPage {
    pub data: *const c_void,
    pub nbytes: usize,
}

unsafe impl Send for LibdeflateGdeflateDecompressor {}
unsafe impl Sync for LibdeflateGdeflateDecompressor {}
unsafe impl Send for LibdeflateDecompressor {}
unsafe impl Sync for LibdeflateDecompressor {}

extern "C" {
    pub fn CityHash64_c(buf: *const u8, len: usize) -> u64;

    pub fn libdeflate_alloc_gdeflate_decompressor() -> *mut LibdeflateGdeflateDecompressor;
    pub fn libdeflate_free_gdeflate_decompressor(d: *mut LibdeflateGdeflateDecompressor);
    pub fn libdeflate_gdeflate_decompress(
        d: *mut LibdeflateGdeflateDecompressor,
        in_pages: *const LibdeflateGdeflateInPage,
        num_in_pages: usize,
        out_buf: *mut c_void,
        out_nbytes_avail: usize,
        actual_out_nbytes_ret: *mut usize,
    ) -> i32;

    pub fn libdeflate_alloc_decompressor() -> *mut LibdeflateDecompressor;
    pub fn libdeflate_free_decompressor(d: *mut LibdeflateDecompressor);
    pub fn libdeflate_deflate_decompress(
        d: *mut LibdeflateDecompressor,
        in_buf: *const c_void,
        in_nbytes: usize,
        out_buf: *mut c_void,
        out_nbytes_avail: usize,
        actual_out_nbytes_ret: *mut usize,
    ) -> i32;
}

pub fn city64(key: &str, salt: u16) -> u64 {
    if salt == 0 {
        unsafe { CityHash64_c(key.as_ptr(), key.len()) }
    } else {
        let salted = format!("{}{}", salt, key);
        unsafe { CityHash64_c(salted.as_ptr(), salted.len()) }
    }
}

pub fn gdeflate_decompress(in_data: &[u8], out_buf: &mut [u8]) -> Result<(), String> {
    unsafe {
        let decompressor = libdeflate_alloc_gdeflate_decompressor();
        if decompressor.is_null() {
            return Err("failed to allocate gdeflate decompressor".to_string());
        }
        let in_page = LibdeflateGdeflateInPage {
            data: in_data.as_ptr() as *const c_void,
            nbytes: in_data.len(),
        };
        let res = libdeflate_gdeflate_decompress(
            decompressor,
            &in_page,
            1,
            out_buf.as_mut_ptr() as *mut c_void,
            out_buf.len(),
            std::ptr::null_mut(),
        );
        libdeflate_free_gdeflate_decompressor(decompressor);
        if res == 0 {
            Ok(())
        } else {
            Err(format!("gdeflate decompress failed with error {}", res))
        }
    }
}

pub fn deflate_decompress(in_data: &[u8], out_buf: &mut [u8]) -> Result<(), String> {
    unsafe {
        let decompressor = libdeflate_alloc_decompressor();
        if decompressor.is_null() {
            return Err("failed to allocate deflate decompressor".to_string());
        }
        let res = libdeflate_deflate_decompress(
            decompressor,
            in_data.as_ptr() as *const c_void,
            in_data.len(),
            out_buf.as_mut_ptr() as *mut c_void,
            out_buf.len(),
            std::ptr::null_mut(),
        );
        libdeflate_free_decompressor(decompressor);
        if res == 0 {
            Ok(())
        } else {
            Err(format!("deflate decompress failed with error {}", res))
        }
    }
}
