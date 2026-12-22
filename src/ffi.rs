use std::cell::RefCell;
use std::ffi::c_void;
use std::fmt;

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

const LIBDEFLATE_SUCCESS: i32 = 0;
const LIBDEFLATE_INSUFFICIENT_SPACE: i32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecompressError {
    InsufficientSpace,
    AllocFailed,
    Failed(i32),
}

impl fmt::Display for DecompressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InsufficientSpace => write!(f, "decompression output buffer too small"),
            Self::AllocFailed => write!(f, "failed to allocate decompressor"),
            Self::Failed(code) => write!(f, "decompression failed with error {code}"),
        }
    }
}

struct OwnedDecompressor(*mut LibdeflateDecompressor);

impl Drop for OwnedDecompressor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { libdeflate_free_decompressor(self.0) };
        }
    }
}

struct OwnedGdeflateDecompressor(*mut LibdeflateGdeflateDecompressor);

impl Drop for OwnedGdeflateDecompressor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { libdeflate_free_gdeflate_decompressor(self.0) };
        }
    }
}

thread_local! {
    static DEFLATE_DECOMPRESSOR: RefCell<Option<OwnedDecompressor>> = const { RefCell::new(None) };
    static GDEFLATE_DECOMPRESSOR: RefCell<Option<OwnedGdeflateDecompressor>> = const { RefCell::new(None) };
}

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
    pub fn libdeflate_zlib_decompress(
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

fn with_deflate_decompressor<F, R>(f: F) -> Result<R, DecompressError>
where
    F: FnOnce(*mut LibdeflateDecompressor) -> Result<R, DecompressError>,
{
    DEFLATE_DECOMPRESSOR.with(|cell| {
        let mut slot = cell.borrow_mut();
        let ptr = match slot.as_ref() {
            Some(d) => d.0,
            None => {
                let d = unsafe { libdeflate_alloc_decompressor() };
                if d.is_null() {
                    return Err(DecompressError::AllocFailed);
                }
                *slot = Some(OwnedDecompressor(d));
                d
            }
        };
        f(ptr)
    })
}

fn with_gdeflate_decompressor<F, R>(f: F) -> Result<R, String>
where
    F: FnOnce(*mut LibdeflateGdeflateDecompressor) -> Result<R, String>,
{
    GDEFLATE_DECOMPRESSOR.with(|cell| {
        let mut slot = cell.borrow_mut();
        let ptr = match slot.as_ref() {
            Some(d) => d.0,
            None => {
                let d = unsafe { libdeflate_alloc_gdeflate_decompressor() };
                if d.is_null() {
                    return Err("failed to allocate gdeflate decompressor".to_string());
                }
                *slot = Some(OwnedGdeflateDecompressor(d));
                d
            }
        };
        f(ptr)
    })
}

pub fn gdeflate_decompress(in_data: &[u8], out_buf: &mut [u8]) -> Result<usize, String> {
    with_gdeflate_decompressor(|decompressor| unsafe {
        let in_page = LibdeflateGdeflateInPage {
            data: in_data.as_ptr() as *const c_void,
            nbytes: in_data.len(),
        };
        // `libdeflate_gdeflate_decompress` accumulates into `*actual_out_nbytes_ret` with `+=`.
        let mut actual_out = 0usize;
        let res = libdeflate_gdeflate_decompress(
            decompressor,
            &in_page,
            1,
            out_buf.as_mut_ptr() as *mut c_void,
            out_buf.len(),
            &mut actual_out,
        );
        if res == LIBDEFLATE_SUCCESS {
            Ok(actual_out)
        } else {
            Err(format!("gdeflate decompress failed with error {}", res))
        }
    })
}

pub fn deflate_decompress_exact(in_data: &[u8], out_buf: &mut [u8]) -> Result<(), String> {
    with_deflate_decompressor(|decompressor| unsafe {
        let res = libdeflate_deflate_decompress(
            decompressor,
            in_data.as_ptr() as *const c_void,
            in_data.len(),
            out_buf.as_mut_ptr() as *mut c_void,
            out_buf.len(),
            std::ptr::null_mut(),
        );
        match res {
            LIBDEFLATE_SUCCESS => Ok(()),
            LIBDEFLATE_INSUFFICIENT_SPACE => Err(DecompressError::InsufficientSpace),
            code => Err(DecompressError::Failed(code)),
        }
    })
    .map_err(|e| e.to_string())
}

pub fn deflate_decompress(in_data: &[u8], out_buf: &mut [u8]) -> Result<usize, DecompressError> {
    with_deflate_decompressor(|decompressor| unsafe {
        let mut actual_out = 0usize;
        let res = libdeflate_deflate_decompress(
            decompressor,
            in_data.as_ptr() as *const c_void,
            in_data.len(),
            out_buf.as_mut_ptr() as *mut c_void,
            out_buf.len(),
            &mut actual_out,
        );
        match res {
            LIBDEFLATE_SUCCESS => Ok(actual_out),
            LIBDEFLATE_INSUFFICIENT_SPACE => Err(DecompressError::InsufficientSpace),
            code => Err(DecompressError::Failed(code)),
        }
    })
}

pub fn zlib_decompress(in_data: &[u8], out_buf: &mut [u8]) -> Result<usize, DecompressError> {
    with_deflate_decompressor(|decompressor| unsafe {
        let mut actual_out = 0usize;
        let res = libdeflate_zlib_decompress(
            decompressor,
            in_data.as_ptr() as *const c_void,
            in_data.len(),
            out_buf.as_mut_ptr() as *mut c_void,
            out_buf.len(),
            &mut actual_out,
        );
        match res {
            LIBDEFLATE_SUCCESS => Ok(actual_out),
            LIBDEFLATE_INSUFFICIENT_SPACE => Err(DecompressError::InsufficientSpace),
            code => Err(DecompressError::Failed(code)),
        }
    })
}
