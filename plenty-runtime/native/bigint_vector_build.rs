//! Compile the baseline dispatch and AVX2 kernel independently.
use std::path::Path;

pub const ARCHIVES: [&str; 2] = ["plenty_bigint_dispatch", "plenty_bigint_vector"];

pub fn supported() -> bool {
    std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "linux")
        && std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|arch| arch == "x86_64")
}

pub fn build(native: &Path, out: &Path) {
    for file in [
        "bigint_vector_build.rs",
        "bigint_dispatch.c",
        "bigint_vector.c",
        "bigint_vector_primes.inc",
    ] {
        println!("cargo:rerun-if-changed={}", native.join(file).display());
    }
    if !supported() {
        return;
    }
    crate::native_tools::build(out)
        .file(native.join("bigint_dispatch.c"))
        .flag("-march=x86-64")
        .compile(ARCHIVES[0]);
    crate::native_tools::build(out)
        .file(native.join("bigint_vector.c"))
        .opt_level(3)
        .flag("-march=x86-64")
        .flag("-mavx2")
        .flag("-mfma")
        .flag("-ffp-contract=off")
        .compile(ARCHIVES[1]);
}
