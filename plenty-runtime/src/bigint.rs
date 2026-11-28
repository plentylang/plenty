//! Allocation and status adapter for the exact vector multiplier.
unsafe extern "C" {
    fn bigint_vector_words(na: usize, nb: usize) -> i64;
    fn bigint_vector_product(
        a: *const u64,
        na: usize,
        a_stride: usize,
        b: *const u64,
        nb: usize,
        b_stride: usize,
        out: *mut u64,
        no: usize,
        out_stride: usize,
        scratch: *mut f64,
        ns: usize,
        scratch_stride: usize,
    ) -> bool;
}

/// Shared by the Rust allocation adapter and the native prepared-product dispatcher.
#[unsafe(no_mangle)]
pub extern "C" fn bigint_vector_available() -> bool {
    std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma")
}

/// Return 0 when the portable path should run, 1 on success or 2 on OOM.
///
/// The first nine arguments are the Plenty strided numeric view ABI. Only the checked
/// std.bigint module supplies these input loans and exclusive output loan.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plbi_vector_product(
    a: *const u64,
    na: usize,
    a_stride: usize,
    b: *const u64,
    nb: usize,
    b_stride: usize,
    out: *mut u64,
    no: usize,
    out_stride: usize,
) -> u32 {
    if !bigint_vector_available() {
        return 0;
    }
    // The shape check bounds the scratch size. Reserving a length-zero Vec
    // keeps allocation fallible and leaves initialization to the kernel.
    // SAFETY: the CPU and OS support AVX2 and FMA as required by this kernel.
    let words = unsafe { bigint_vector_words(na, nb) } as usize;
    if words == 0 {
        return 0;
    }
    let mut scratch = Vec::<f64>::new();
    if scratch.try_reserve_exact(words).is_err() {
        return 2;
    }
    // SAFETY: the input/output loans are live for this call. The kernel
    // validates lengths and strides, initializes scratch before reading it
    // and retains no pointers. Rust never reads any of the scratch elements.
    let used = unsafe {
        bigint_vector_product(
            a,
            na,
            a_stride,
            b,
            nb,
            b_stride,
            out,
            no,
            out_stride,
            scratch.as_mut_ptr(),
            words,
            size_of::<f64>(),
        )
    };
    u32::from(used)
}
