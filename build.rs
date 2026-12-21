use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let parser_dir = manifest_dir.join("vendor");

    // Compile CityHash (C++) with extern "C" wrapper
    cc::Build::new()
        .cpp(true)
        .file(parser_dir.join("cityhash/city.cc"))
        .file("src/ffi_cityhash_wrapper.cpp")
        .include(parser_dir.join("cityhash"))
        .flag_if_supported("-std=c++14")
        .compile("cityhash");

    // Compile libdeflate with GDeflate support (C)
    let libdeflate_dir = parser_dir.join("libdeflate");
    let mut deflate_build = cc::Build::new();
    deflate_build
        .file(libdeflate_dir.join("lib/gdeflate_decompress.c"))
        .file(libdeflate_dir.join("lib/deflate_decompress.c"))
        .file(libdeflate_dir.join("lib/zlib_decompress.c"))
        .file(libdeflate_dir.join("lib/utils.c"))
        .file(libdeflate_dir.join("lib/crc32.c"))
        .file(libdeflate_dir.join("lib/adler32.c"));

    #[cfg(target_arch = "x86_64")]
    {
        deflate_build.file(libdeflate_dir.join("lib/x86/cpu_features.c"));
    }
    #[cfg(target_arch = "aarch64")]
    {
        deflate_build.file(libdeflate_dir.join("lib/arm/cpu_features.c"));
    }

    deflate_build
        .include(&libdeflate_dir)
        .include(libdeflate_dir.join("lib"))
        .include(libdeflate_dir.join("common"))
        .compile("deflate");

    println!("cargo:rerun-if-changed=build.rs");
}
