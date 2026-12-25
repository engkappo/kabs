//! Linker settings the Android build of the RAR library needs.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("android") {
        return;
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    // Android keeps the thread functions inside libc, but the RAR library's
    // build script asks for libpthread, so give the linker an empty one.
    std::fs::write(out.join("libpthread.a"), b"!<arch>\n").expect("write libpthread.a");
    println!("cargo:rustc-link-search=native={}", out.display());

    if std::env::var_os("CARGO_FEATURE_RAR").is_some() {
        // It is C++ and leaves linking the runtime to us.
        println!("cargo:rustc-link-arg-cdylib=-lc++_static");
        println!("cargo:rustc-link-arg-cdylib=-lc++abi");
    }
    // Fail the build, not the app, if anything is still missing.
    println!("cargo:rustc-link-arg-cdylib=-Wl,--no-undefined");
    // Required by devices that use 16 KB memory pages.
    println!("cargo:rustc-link-arg-cdylib=-Wl,-z,max-page-size=16384");
}
