// Compile this file for baseline x86-64, independently of the AVX2 object.
#include <immintrin.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

size_t vector_operator_words(size_t na, size_t nb);
bool vector_operator_product(const uint64_t *a, size_t na, const uint64_t *b, size_t nb,
                             uint64_t *out, size_t out_len, double *scratch, size_t scratch_len);

static bool vector_rounding_supported(unsigned mxcsr) {
    // FMA reduction assumes round-to-nearest with exceptions masked.
    return (mxcsr & 0x7f80) == 0x1f80;
}

int64_t bigint_vector_words(size_t na, size_t nb) {
    return vector_rounding_supported(_mm_getcsr()) ? (int64_t)vector_operator_words(na, nb) : 0;
}

bool bigint_vector_product(const uint64_t *a, size_t na, size_t as,
                           const uint64_t *b, size_t nb, size_t bs,
                           uint64_t *out, size_t no, size_t os,
                           double *scratch, size_t ns, size_t ss) {
    if (as != sizeof(*a) || bs != sizeof(*b) || os != sizeof(*out) || ss != sizeof(*scratch))
        return false;
    unsigned mxcsr = _mm_getcsr();
    if (!vector_rounding_supported(mxcsr))
        return false;
    bool result = vector_operator_product(a, na, b, nb, out, no, scratch, ns);
    // Keep the caller's floating-point status flags across this integer operation.
    _mm_setcsr(mxcsr);
    return result;
}
