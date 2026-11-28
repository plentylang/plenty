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

bool bigint_vector_available(void);
size_t vector_prepared_rows(size_t width, bool cyclic);
void vector_prepare(const uint64_t *words, size_t len, size_t width, bool cyclic, double *data);
void vector_prepared_product(const uint64_t *words, size_t len, size_t width, bool cyclic,
                             const double *data, double *rows, uint64_t *out);

int64_t plbi_vector_prepared_rows(size_t width, bool cyclic) {
    if (!bigint_vector_available() || !vector_rounding_supported(_mm_getcsr()))
        return 0;
    return (int64_t)vector_prepared_rows(width, cyclic);
}

// The row counts are bounded by vector_prepared_rows. Reserve enough padding
// for a double-aligned region even if the caller's byte storage is unaligned.
static size_t vector_buffer_bytes(size_t words) {
    return words * sizeof(double) + _Alignof(double) - 1;
}

static size_t vector_buffer_offset(const uint8_t *bytes) {
    return (0 - (uintptr_t)bytes) & (_Alignof(double) - 1);
}

bool plbi_vector_prepare(const uint64_t *words, size_t len, size_t word_stride, size_t width,
                         bool cyclic, uint8_t *data, size_t count, size_t data_stride) {
    size_t rows = plbi_vector_prepared_rows(width, cyclic);
    if (!rows || (cyclic ? len > width : len != width) ||
        word_stride != sizeof(*words) || data_stride != 1 || count != vector_buffer_bytes(3 * rows))
        return false;
    unsigned mxcsr = _mm_getcsr();
    vector_prepare(words, len, width, cyclic, (double *)(data + vector_buffer_offset(data)));
    _mm_setcsr(mxcsr);
    return true;
}

bool plbi_vector_prepared_product(const uint64_t *words, size_t len, size_t word_stride,
                                  const uint8_t *data, size_t count, size_t data_stride,
                                  uint8_t *rows, size_t scratch_count, size_t scratch_stride,
                                  uint64_t *out, size_t out_len, size_t out_stride, bool cyclic) {
    size_t width = cyclic ? out_len : len;
    size_t row_words = plbi_vector_prepared_rows(width, cyclic);
    if (!row_words || (cyclic ? len > width : out_len != 2 * width) ||
        word_stride != sizeof(*words) || data_stride != 1 ||
        scratch_stride != 1 || out_stride != sizeof(*out) ||
        count != vector_buffer_bytes(3 * row_words) || scratch_count < vector_buffer_bytes(row_words))
        return false;
    unsigned mxcsr = _mm_getcsr();
    const double *prepared = (const double *)(data + vector_buffer_offset(data));
    double *scratch = (double *)(rows + vector_buffer_offset(rows));
    vector_prepared_product(words, len, width, cyclic, prepared, scratch, out);
    _mm_setcsr(mxcsr);
    return true;
}
