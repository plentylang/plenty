// Exact small-prime NTT/CRT. Shared with the standalone benchmark.
#include <assert.h>
#include <immintrin.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>

typedef __uint128_t u128;
typedef __m256d Vec;
enum { MAX_PRIMES = 6, MAX_WORDS = 6, TRUNCATION_BLOCK = 256 };
typedef enum { FLAT, BLOCKED, PACKED, TRUNCATED, ADAPTIVE } Mode;

typedef struct {
    uint64_t modulus;
    uint64_t witness;
} Prime;

static const Prime primes[MAX_PRIMES] = {
#define VECTOR_PRIME(p, witness) {p, witness},
#include "bigint_vector_primes.inc"
#undef VECTOR_PRIME
};

typedef struct {
    uint64_t p;
    double reciprocal;
    const double *forward;
    const double *inverse;
    double imag;
    double inv_length;
    double radix64;
    double radix96;
} Field;

typedef struct {
    size_t n;
    size_t na;
    size_t nb;
    unsigned bits;
    unsigned count;
} Profile;

typedef struct {
    Profile profile;
    Field fields[MAX_PRIMES];
    double inverse[MAX_PRIMES][MAX_PRIMES];
    double *residues;
    double *right;
    double *root_storage;
} Plan;

static uint64_t power(uint64_t value, uint64_t exponent, uint64_t prime) {
    uint64_t result = 1;
    for (; exponent; exponent >>= 1, value = (u128)value * value % prime) {
        if (exponent & 1)
            result = (u128)result * value % prime;
    }
    return result;
}

static size_t ceil_pow2(size_t n) {
    size_t result = 1;
    while (result < n)
        result *= 2;
    return result;
}

static unsigned log2_pow2(size_t n) { return __builtin_ctzll(n); }

static size_t round_up(size_t size, size_t block) {
    return (size + block - 1) & ~(block - 1);
}

static const struct {
    unsigned count, bits;
} packing_options[] = {
    {4, 80},  {4, 84},  {4, 88},  {4, 92},  {5, 108},
    {5, 112}, {5, 116}, {6, 132}, {6, 136}, {6, 140},
};

enum { PACKING_OPTIONS = sizeof(packing_options) / sizeof(*packing_options) };

static Profile packing_profile(size_t a, size_t b, size_t option, bool tight_bound) {
    unsigned bits = packing_options[option].bits, count = packing_options[option].count;
    size_t na = (64 * a + bits - 1) / bits;
    size_t nb = (64 * b + bits - 1) / bits;
    size_t short_len = na < nb ? na : nb;
    // Each prime exceeds (15/16)*2^50 and (15/16)^6 > 1/2.
    // The earlier bound used only p > 2^49 for each prime.
    unsigned capacity = tight_bound ? 50 * count - 1 : 49 * count;
    if (capacity < 2 * bits + log2_pow2(ceil_pow2(short_len)))
        return (Profile){0};
    size_t n = ceil_pow2(na + nb - 1);
    if (n > (UINT64_C(1) << 32))
        return (Profile){0};
    return (Profile){n < 4 ? 4 : n, na, nb, bits, count};
}

static size_t transform_points(Profile profile, Mode mode) {
    if (mode >= TRUNCATED && profile.n >= TRUNCATION_BLOCK)
        return round_up(profile.na + profile.nb - 1, TRUNCATION_BLOCK);
    return profile.n;
}

static Profile select_profile(size_t a, size_t b, Mode mode, unsigned forced_bits,
                              bool tight_bound) {
    Profile best = {0};
    uint64_t best_cost = UINT64_MAX;
    for (size_t i = 0; i < PACKING_OPTIONS; i++) {
        Profile profile = packing_profile(a, b, i, tight_bound);
        if (!profile.n || (forced_bits && profile.bits != forced_bits))
            continue;
        size_t points = mode == ADAPTIVE ? transform_points(profile, mode) : profile.n;
        uint64_t cost = profile.count * log2_pow2(profile.n) * points;
        // Approximate Malachite's occupancy discount in fixed point.
        if (mode == ADAPTIVE)
            cost *= 1024 - 256 * points / profile.n;
        if (cost < best_cost || (cost == best_cost && profile.bits > best.bits)) {
            best = profile;
            best_cost = cost;
        }
    }
    return best;
}

static void fill_roots(double *table, size_t count, uint64_t root, const Field *f);

#ifdef VECTOR_ROOTS_HEADER
#include VECTOR_ROOTS_HEADER
#endif

static Plan plan_with_roots(Profile profile, Mode mode, bool use_tables,
                           double *residues, double *right, const double *roots) {
    Plan plan = {.profile = profile, .residues = residues, .right = right};
    size_t n = profile.n;
    for (unsigned i = 0; i < plan.profile.count; i++) {
        uint64_t p = primes[i].modulus;
        uint64_t g = primes[i].witness;
        // Proth's theorem proves primality and this witness supplies
        // a full-order root for each transform length.
        assert((p & UINT64_C(0xffffffff)) == 1 && p > (15ULL << 46) && p < (1ULL << 50));
        assert(power(g, (p - 1) / 2, p) == p - 1);
        Field *f = &plan.fields[i];
        f->p = p;
        f->reciprocal = 1.0 / p;
        f->imag = power(g, (p - 1) / 4, p);
        f->inv_length = power(n, p - 2, p);
        f->radix64 = (UINT64_MAX % p + 1) % p;
        if (mode >= PACKED)
            f->radix96 = power(2, 96, p);
#ifdef VECTOR_ROOTS_HEADER
        if (use_tables) {
            f->forward = vector_roots[i][0];
            f->inverse = vector_roots[i][1];
        } else
#else
        (void)use_tables;
#endif
        {
            f->forward = roots + 2 * i * (n - 1);
            f->inverse = f->forward + n - 1;
        }
        for (unsigned j = 0; j < i; j++)
            plan.inverse[i][j] = power(primes[j].modulus % p, p - 2, p);
    }
    return plan;
}

static Plan initialize_plan(Profile profile, Mode mode, bool use_tables,
                            double *residues, double *right, double *roots) {
    Plan plan = plan_with_roots(profile, mode, use_tables, residues, right, roots);
    plan.root_storage = roots;
    if (!use_tables) {
        size_t n = profile.n;
        for (unsigned i = 0; i < profile.count; i++) {
            const Field *f = &plan.fields[i];
            double *forward = roots + 2 * i * (n - 1);
            double *inverse = forward + n - 1;
            for (size_t h = 1; h < n; h *= 2) {
                uint64_t w = power(primes[i].witness, (f->p - 1) / (2 * h), f->p);
                uint64_t winv = power(w, f->p - 2, f->p);
                fill_roots(forward + h - 1, h, w, f);
                fill_roots(inverse + h - 1, h, winv, f);
            }
        }
    }
    return plan;
}

static inline Vec wrap_upper(Vec a, Vec p) {
    return _mm256_sub_pd(a, _mm256_and_pd(_mm256_cmp_pd(a, p, _CMP_GE_OQ), p));
}

static inline Vec wrap_lower(Vec a, Vec p) {
    return _mm256_add_pd(a, _mm256_and_pd(_mm256_cmp_pd(a, _mm256_setzero_pd(), _CMP_LT_OQ), p));
}

static inline Vec add(Vec a, Vec b, Vec p) { return wrap_upper(_mm256_add_pd(a, b), p); }

static inline Vec sub(Vec a, Vec b, Vec p) { return wrap_lower(_mm256_sub_pd(a, b), p); }

static inline Vec mul(Vec a, Vec b, Vec p, Vec reciprocal) {
    // With a,b < p < 2^50, the error in evaluating (a*b)/p
    // is < 0.376. Rounding to nearest adds at most 0.5; the
    // two FMA differences are exact integers and |result| < p.
    Vec hi = _mm256_mul_pd(a, b);
    Vec lo = _mm256_fmsub_pd(a, b, hi);
    Vec q = _mm256_round_pd(_mm256_mul_pd(hi, reciprocal),
                            _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC);
    return wrap_lower(_mm256_add_pd(_mm256_fnmadd_pd(q, p, hi), lo), p);
}

static void fill_roots(double *table, size_t count, uint64_t root, const Field *f) {
    uint64_t square = (u128)root * root % f->p;
    if (count < 4) {
        table[0] = 1;
        if (count == 2)
            table[1] = root;
        return;
    }
    uint64_t cube = (u128)square * root % f->p;
    uint64_t fourth = (u128)square * square % f->p;
    Vec values = _mm256_setr_pd(1.0, root, square, cube);
    Vec step = _mm256_set1_pd(fourth);
    Vec p = _mm256_set1_pd(f->p), r = _mm256_set1_pd(f->reciprocal);
    for (size_t i = 0; i < count; i += 4) {
        _mm256_storeu_pd(table + i, values);
        values = mul(values, step, p, r);
    }
}

static inline double mul_scalar(double a, double b, const Field *f) {
    double hi = a * b;
    double lo = __builtin_fma(a, b, -hi);
    double q = _mm_cvtsd_f64(_mm_round_sd(_mm_setzero_pd(), _mm_set_sd(hi * f->reciprocal),
                                          _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC));
    double r = __builtin_fma(-q, (double)f->p, hi) + lo;
    return r < 0 ? r + f->p : r;
}

static inline void scalar_stage(double *data, size_t h, const Field *f, bool inverse) {
    const double *roots = (inverse ? f->inverse : f->forward) + h - 1;
    for (size_t j = 0; j < h; j++) {
        double a = data[j], b = data[j + h], w = roots[j];
        if (inverse)
            b = mul_scalar(b, w, f);
        double sum = a + b, diff = a - b;
        data[j] = sum >= f->p ? sum - f->p : sum;
        diff = diff < 0 ? diff + f->p : diff;
        data[j + h] = inverse ? diff : mul_scalar(diff, w, f);
    }
}

static void small_transform(double *data, size_t n, const Field *f, bool inverse) {
    for (size_t h = inverse ? 1 : n / 2; h && h < n; h = inverse ? 2 * h : h / 2)
        for (size_t start = 0; start < n; start += 2 * h)
            scalar_stage(data + start, h, f, inverse);
}

static inline void pair_stage(double *data, size_t h, const Field *f, bool inverse) {
    const double *roots = (inverse ? f->inverse : f->forward) + h - 1;
    Vec p = _mm256_set1_pd(f->p), r = _mm256_set1_pd(f->reciprocal);
    for (size_t j = 0; j < h; j += 4) {
        Vec a = _mm256_loadu_pd(data + j);
        Vec b = _mm256_loadu_pd(data + j + h);
        Vec w = _mm256_loadu_pd(roots + j);
        if (inverse)
            b = mul(b, w, p, r);
        _mm256_storeu_pd(data + j, add(a, b, p));
        Vec difference = sub(a, b, p);
        _mm256_storeu_pd(data + j + h, inverse ? difference : mul(difference, w, p, r));
    }
}

static inline void fused_stage(double *data, size_t h, const Field *f, bool inverse) {
    const double *roots = inverse ? f->inverse : f->forward;
    Vec p = _mm256_set1_pd(f->p), r = _mm256_set1_pd(f->reciprocal);
    for (size_t j = 0; j < h; j += 4) {
        Vec a = _mm256_loadu_pd(data + j);
        Vec b = _mm256_loadu_pd(data + h + j);
        Vec c = _mm256_loadu_pd(data + 2 * h + j);
        Vec d = _mm256_loadu_pd(data + 3 * h + j);
        Vec w = _mm256_loadu_pd(roots + 2 * h - 1 + j);
        Vec w2 = _mm256_loadu_pd(roots + h - 1 + j);
        Vec wi = _mm256_loadu_pd(roots + 3 * h - 1 + j);
        if (inverse) {
            b = mul(b, w2, p, r);
            d = mul(d, w2, p, r);
            Vec ab = add(a, b, p), cd = add(c, d, p);
            Vec da = sub(a, b, p), dc = sub(c, d, p);
            cd = mul(cd, w, p, r);
            dc = mul(dc, wi, p, r);
            a = add(ab, cd, p);
            b = add(da, dc, p);
            c = sub(ab, cd, p);
            d = sub(da, dc, p);
        } else {
            Vec ac = add(a, c, p), bd = add(b, d, p);
            Vec da = mul(sub(a, c, p), w, p, r);
            Vec db = mul(sub(b, d, p), wi, p, r);
            a = add(ac, bd, p);
            b = mul(sub(ac, bd, p), w2, p, r);
            c = add(da, db, p);
            d = mul(sub(da, db, p), w2, p, r);
        }
        _mm256_storeu_pd(data + j, a);
        _mm256_storeu_pd(data + h + j, b);
        _mm256_storeu_pd(data + 2 * h + j, c);
        _mm256_storeu_pd(data + 3 * h + j, d);
    }
}

static inline void transpose4(Vec *a, Vec *b, Vec *c, Vec *d) {
    Vec ab0 = _mm256_unpacklo_pd(*a, *b), ab1 = _mm256_unpackhi_pd(*a, *b);
    Vec cd0 = _mm256_unpacklo_pd(*c, *d), cd1 = _mm256_unpackhi_pd(*c, *d);
    *a = _mm256_permute2f128_pd(ab0, cd0, 0x20);
    *b = _mm256_permute2f128_pd(ab1, cd1, 0x20);
    *c = _mm256_permute2f128_pd(ab0, cd0, 0x31);
    *d = _mm256_permute2f128_pd(ab1, cd1, 0x31);
}

static inline void leaf4x4(double *data, const Field *f, bool inverse) {
    Vec a = _mm256_loadu_pd(data), b = _mm256_loadu_pd(data + 4);
    Vec c = _mm256_loadu_pd(data + 8), d = _mm256_loadu_pd(data + 12);
    transpose4(&a, &b, &c, &d);
    Vec p = _mm256_set1_pd(f->p), r = _mm256_set1_pd(f->reciprocal);
    Vec imag = _mm256_set1_pd(inverse ? f->p - f->imag : f->imag);
    if (inverse) {
        Vec ab = add(a, b, p), cd = add(c, d, p);
        Vec ba = sub(a, b, p), dc = mul(sub(c, d, p), imag, p, r);
        a = add(ab, cd, p);
        b = add(ba, dc, p);
        c = sub(ab, cd, p);
        d = sub(ba, dc, p);
    } else {
        Vec ac = add(a, c, p), bd = add(b, d, p);
        Vec ca = sub(a, c, p), db = mul(sub(b, d, p), imag, p, r);
        a = add(ac, bd, p);
        b = sub(ac, bd, p);
        c = add(ca, db, p);
        d = sub(ca, db, p);
    }
    transpose4(&a, &b, &c, &d);
    _mm256_storeu_pd(data, a);
    _mm256_storeu_pd(data + 4, b);
    _mm256_storeu_pd(data + 8, c);
    _mm256_storeu_pd(data + 12, d);
}

// Recursing into contiguous quarters keeps late forward and early inverse
// butterflies within the same small region; each sweep fuses two stages.
static void blocked_transform(double *data, size_t n, const Field *f, bool inverse) {
    if (n < 16) {
        small_transform(data, n, f, inverse);
        return;
    }
    size_t h = n / 4;
    if (!inverse)
        fused_stage(data, h, f, false);
    if (h <= 8) {
        if (h == 8 && !inverse)
            for (size_t j = 0; j < 4; j++)
                pair_stage(data + 8 * j, 4, f, false);
        leaf4x4(data, f, inverse);
        if (h == 8)
            leaf4x4(data + 16, f, inverse);
        if (h == 8 && inverse)
            for (size_t j = 0; j < 4; j++)
                pair_stage(data + 8 * j, 4, f, true);
    } else {
        for (size_t j = 0; j < 4; j++)
            blocked_transform(data + j * h, h, f, inverse);
    }
    if (inverse)
        fused_stage(data, h, f, true);
}

// Same decimation-in-frequency order as the blocked transform. Each cut
// is on a vector boundary and complete subtrees use the radix-4 kernel.
static void forward_prefix(double *data, size_t n, size_t inputs, size_t count,
                           const Field *f) {
    if (count == n) {
        blocked_transform(data, n, f, false);
        return;
    }
    size_t h = n / 2;
    size_t present = inputs < h ? inputs : h;
    size_t paired = inputs - present;
    Vec p = _mm256_set1_pd(f->p), r = _mm256_set1_pd(f->reciprocal);
    double *right = data + h;
    const double *roots = f->forward + h - 1;
    for (size_t i = 0; i < paired; i += 4) {
        Vec a = _mm256_loadu_pd(data + i), b = _mm256_loadu_pd(right + i);
        _mm256_storeu_pd(data + i, add(a, b, p));
        if (count > h)
            _mm256_storeu_pd(right + i, mul(sub(a, b, p), _mm256_loadu_pd(roots + i), p, r));
    }
    if (count <= h) {
        forward_prefix(data, h, present, count, f);
        return;
    }
    for (size_t i = paired; i < present; i += 4)
        _mm256_storeu_pd(right + i, mul(_mm256_loadu_pd(data + i), _mm256_loadu_pd(roots + i), p, r));
    blocked_transform(data, h, f, false);
    forward_prefix(right, h, present, count - h, f);
}

// Beyond count are known time-domain coefficients scaled by n. The
// initial tail is zero. Each recursion derives its own known tail.
static void inverse_prefix(double *data, size_t n, size_t count, const Field *f) {
    if (count == n) {
        blocked_transform(data, n, f, true);
        return;
    }
    size_t h = n / 2;
    double *right = data + h;
    Vec p = _mm256_set1_pd(f->p), r = _mm256_set1_pd(f->reciprocal);
    if (count <= h) {
        Vec half = _mm256_set1_pd((f->p + 1) / 2);
        for (size_t i = count; i < h; i += 4) {
            Vec sum = add(_mm256_loadu_pd(data + i), _mm256_loadu_pd(right + i), p);
            _mm256_storeu_pd(data + i, mul(sum, half, p, r));
        }
        inverse_prefix(data, h, count, f);
        for (size_t i = 0; i < count; i += 4) {
            Vec a = _mm256_loadu_pd(data + i);
            _mm256_storeu_pd(data + i, sub(add(a, a, p), _mm256_loadu_pd(right + i), p));
        }
        return;
    }
    size_t tail = count - h;
    blocked_transform(data, h, f, true);
    const double *roots = f->forward + h - 1;
    for (size_t i = tail; i < h; i += 4) {
        Vec a = _mm256_loadu_pd(data + i);
        Vec diff = sub(a, _mm256_loadu_pd(right + i), p);
        _mm256_storeu_pd(data + i, add(a, diff, p));
        _mm256_storeu_pd(right + i, mul(diff, _mm256_loadu_pd(roots + i), p, r));
    }
    inverse_prefix(right, h, tail, f);
    const double *inverse = f->inverse + h - 1;
    for (size_t i = 0; i < tail; i += 4) {
        Vec a = _mm256_loadu_pd(data + i);
        Vec b = mul(_mm256_loadu_pd(right + i), _mm256_loadu_pd(inverse + i), p, r);
        _mm256_storeu_pd(data + i, add(a, b, p));
        _mm256_storeu_pd(right + i, sub(a, b, p));
    }
}

static void flat_transform(double *data, size_t n, const Field *f, bool inverse) {
    for (size_t h = inverse ? 1 : n / 2; h && h < n; h = inverse ? 2 * h : h / 2) {
        for (size_t start = 0; start < n; start += 2 * h) {
            if (h >= 4)
                pair_stage(data + start, h, f, inverse);
            else
                scalar_stage(data + start, h, f, inverse);
        }
    }
}

static uint64_t shifted_word(const uint64_t *words, size_t len, size_t bit) {
    size_t i = bit / 64;
    unsigned shift = bit % 64;
    if (i >= len)
        return 0;
    uint64_t low = words[i] >> shift;
    if (shift && i + 1 < len)
        low |= words[i + 1] << (64 - shift);
    return low;
}

static inline double reduce_word(uint64_t word, const Field *f) {
    // Split into exactly representable 32-bit chunks.
    double r = mul_scalar((double)(word >> 32), 4294967296.0, f) + (uint32_t)word;
    return r >= f->p ? r - f->p : r;
}

static void pack(const uint64_t *words, size_t len, double *row, size_t count,
                 const Profile *profile, const Field *f) {
    const unsigned bits = profile->bits;
    // Each candidate packs 65–192 bits. One or two high words
    // are combined in Horner form using 2^64 modulo p.
    unsigned top_bits = (bits - 1) % 64 + 1;
    uint64_t mask = UINT64_MAX >> (64 - top_bits);
    size_t top = (bits - 1) / 64;
    for (size_t i = 0; i < count; i++) {
        size_t bit = i * bits;
        double r = reduce_word(shifted_word(words, len, bit + 64 * top) & mask, f);
        for (size_t j = top; j; j--) {
            r = mul_scalar(r, f->radix64, f) +
                reduce_word(shifted_word(words, len, bit + 64 * (j - 1)), f);
            if (r >= f->p)
                r -= f->p;
        }
        row[i] = r;
    }
    memset(row + count, 0, (profile->n - count) * sizeof(*row));
}

static void pack_rows(const uint64_t *words, size_t len, double *rows, size_t count,
                      const Plan *plan) {
    const Profile *profile = &plan->profile;
    const unsigned bits = profile->bits;
    const uint64_t low_mask = (UINT64_C(1) << 48) - 1;
    const unsigned middle_bits = bits < 96 ? bits - 48 : 48;
    const uint64_t middle_mask = (UINT64_C(1) << middle_bits) - 1;
    Vec p[MAX_PRIMES], reciprocal[MAX_PRIMES], radix96[MAX_PRIMES];
    for (unsigned j = 0; j < profile->count; j++) {
        p[j] = _mm256_set1_pd(plan->fields[j].p);
        reciprocal[j] = _mm256_set1_pd(plan->fields[j].reciprocal);
        radix96[j] = _mm256_set1_pd(plan->fields[j].radix96);
    }
    // Extract each coefficient once. Chunks of at most 48 bits convert
    // exactly and are smaller than every prime. Each vector holds four
    // consecutive coefficients so it can be stored in the prime's row.
    for (size_t i = 0; i < count; i += 4) {
        double lows[4] = {0}, middles[4] = {0}, highs[4] = {0};
        for (size_t j = 0; j < 4 && i + j < count; j++) {
            size_t bit = (i + j) * bits;
            lows[j] = shifted_word(words, len, bit) & low_mask;
            middles[j] = shifted_word(words, len, bit + 48) & middle_mask;
            if (bits > 96)
                highs[j] = shifted_word(words, len, bit + 96) & ((UINT64_C(1) << (bits - 96)) - 1);
        }
        Vec low = _mm256_loadu_pd(lows), mid = _mm256_loadu_pd(middles), high = _mm256_loadu_pd(highs);
        const Vec radix48 = _mm256_set1_pd(0x1p48);
        for (unsigned j = 0; j < profile->count; j++) {
            Vec digit = add(low, mul(mid, radix48, p[j], reciprocal[j]), p[j]);
            if (bits > 96)
                digit = add(digit, mul(high, radix96[j], p[j], reciprocal[j]), p[j]);
            _mm256_storeu_pd(rows + j * profile->n + i, digit);
        }
    }
    size_t padded = round_up(count, 4);
    for (unsigned j = 0; j < profile->count; j++)
        memset(rows + j * profile->n + padded, 0, (profile->n - padded) * sizeof(double));
}

static inline void recover_digits(const Plan *plan, size_t row, double unpacked[][4]) {
    Vec digits[MAX_PRIMES];
    for (unsigned i = 0; i < plan->profile.count; i++) {
        const Field *f = &plan->fields[i];
        Vec p = _mm256_set1_pd(f->p), r = _mm256_set1_pd(f->reciprocal);
        Vec digit = _mm256_loadu_pd(plan->residues + i * plan->profile.n + row);
        for (unsigned j = 0; j < i; j++)
            digit = mul(sub(digit, wrap_upper(digits[j], p), p),
                        _mm256_set1_pd(plan->inverse[i][j]), p, r);
        digits[i] = digit;
        _mm256_storeu_pd(unpacked[i], digit);
    }
}

static void recover(Plan *plan, uint64_t *out, size_t words) {
    const Profile *profile = &plan->profile;
    size_t coefficients = profile->na + profile->nb - 1;
    size_t output_bit = 0;
    uint64_t coefficient[MAX_WORDS + 1] = {0};
    memset(out, 0, words * sizeof(*out));
    for (size_t row = 0; row < coefficients; row += 4) {
        double unpacked[MAX_PRIMES][4];
        recover_digits(plan, row, unpacked);
        for (size_t j = 0; j < 4 && row + j < coefficients; j++) {
            uint64_t value[MAX_WORDS] = {0};
            size_t used = 1;
            for (unsigned i = profile->count; i > 0; i--) {
                uint64_t carry = unpacked[i - 1][j];
                for (size_t k = 0; k < used; k++) {
                    u128 next = (u128)value[k] * primes[i - 1].modulus + carry;
                    value[k] = next;
                    carry = next >> 64;
                }
                if (carry)
                    value[used++] = carry;
            }
            uint64_t carry = 0;
            for (size_t k = 0; k < MAX_WORDS; k++) {
                u128 next = (u128)coefficient[k] + value[k] + carry;
                coefficient[k] = next;
                carry = next >> 64;
            }
            assert(!carry);
            unsigned available = profile->bits;
            for (size_t k = 0; available && output_bit < 64 * words; k++) {
                unsigned take = available > 64 ? 64 : available;
                unsigned shift = output_bit % 64;
                size_t dest = output_bit / 64;
                uint64_t low = coefficient[k] & (UINT64_MAX >> (64 - take));
                out[dest] |= low << shift;
                if (shift && dest + 1 < words)
                    out[dest + 1] |= low >> (64 - shift);
                output_bit += take;
                available -= take;
            }
            size_t skip = profile->bits / 64;
            unsigned shift = profile->bits % 64;
            for (size_t k = 0; k < MAX_WORDS - skip; k++)
                coefficient[k] = (coefficient[k + skip] >> shift) |
                                 (shift ? coefficient[k + skip + 1] << (64 - shift) : 0);
            memset(coefficient + MAX_WORDS - skip, 0, skip * sizeof(uint64_t));
        }
    }
    // The final carry may fill the last few bits of the exact product.
    size_t k = 0;
    while (output_bit < 64 * words) {
        unsigned shift = output_bit % 64;
        size_t dest = output_bit / 64;
        out[dest] |= coefficient[k] << shift;
        if (shift && dest + 1 < words)
            out[dest + 1] |= coefficient[k] >> (64 - shift);
        output_bit += 64;
        k++;
    }
}

static void product(Plan *plan, const uint64_t *a, size_t na, const uint64_t *b, size_t nb,
                    uint64_t *output, Mode mode) {
    const Profile *profile = &plan->profile;
    size_t n = profile->n;
    size_t count = transform_points(*profile, mode);
    void (*transform)(double *, size_t, const Field *, bool) =
        mode == FLAT ? flat_transform : blocked_transform;
    if (mode >= PACKED) {
        pack_rows(a, na, plan->residues, profile->na, plan);
        pack_rows(b, nb, plan->right, profile->nb, plan);
    }
    for (unsigned i = 0; i < profile->count; i++) {
        const Field *f = &plan->fields[i];
        double *left = plan->residues + i * n;
        double *right = plan->right + (mode >= PACKED ? i * n : 0);
        if (mode < PACKED) {
            pack(a, na, left, profile->na, profile, f);
            pack(b, nb, right, profile->nb, profile, f);
        }
        if (count < n) {
            forward_prefix(left, n, round_up(profile->na, 4), count, f);
            forward_prefix(right, n, round_up(profile->nb, 4), count, f);
        } else {
            transform(left, n, f, false);
            transform(right, n, f, false);
        }
        Vec p = _mm256_set1_pd(f->p), r = _mm256_set1_pd(f->reciprocal);
        Vec normalization = _mm256_set1_pd(f->inv_length);
        for (size_t j = 0; j < count; j += 4) {
            Vec b = mul(_mm256_loadu_pd(right + j), normalization, p, r);
            _mm256_storeu_pd(left + j, mul(_mm256_loadu_pd(left + j), b, p, r));
        }
        if (count < n) {
            memset(left + count, 0, (n - count) * sizeof(double));
            inverse_prefix(left, n, count, f);
        } else {
            transform(left, n, f, true);
        }
    }
    recover(plan, output, na + nb);
}

#ifndef VECTOR_STANDALONE
// This object is compiled with AVX2/FMA. Enter it only from the baseline
// dispatcher after checking both features and the floating-point environment.
static Profile operator_profile(size_t na, size_t nb) {
    size_t shorter = na < nb ? na : nb;
    size_t longer = na > nb ? na : nb;
    if (shorter < 1024 || longer > 262144 || longer > 4 * shorter)
        return (Profile){0};
    return select_profile(na, nb, TRUNCATED, 0, true);
}

static bool operator_tables(Profile profile) {
#ifdef VECTOR_ROOTS_HEADER
    if (profile.n <= VECTOR_ROOT_LIMIT)
        return true;
#else
    (void)profile;
#endif
    return false;
}

static size_t plan_words(Profile profile, bool use_tables) {
    size_t n = profile.n;
    return 2 * profile.count * (use_tables ? n : 2 * n - 1);
}

size_t vector_operator_words(size_t na, size_t nb) {
    Profile profile = operator_profile(na, nb);
    return profile.n ? plan_words(profile, operator_tables(profile)) : 0;
}

bool vector_operator_product(const uint64_t *a, size_t na, const uint64_t *b, size_t nb,
                             uint64_t *out, size_t out_len, double *scratch, size_t scratch_len) {
    Profile profile = operator_profile(na, nb);
    bool use_tables = operator_tables(profile);
    size_t row_words = profile.count * profile.n;
    if (!row_words || out_len != na + nb || scratch_len < plan_words(profile, use_tables))
        return false;
    Plan plan = initialize_plan(profile, TRUNCATED, use_tables, scratch, scratch + row_words,
                                scratch + 2 * row_words);
    product(&plan, a, na, b, nb, out, TRUNCATED);
    return true;
}

// For the cyclic product, one coefficient is one limb. The sum of at
// most 2^18 products of two 64-bit words is below 2^146, which fits in
// the product of the first three primes (greater than 2^149).
enum { CYCLIC_PRIMES = 3, CYCLIC_MIN_LIMBS = 4096, CYCLIC_MAX_LIMBS = 262144 };

static Profile prepared_profile(size_t width, bool cyclic) {
    if (!cyclic) {
        // Reusing the short operand across blocks pays off at narrower
        // widths than a single product. Keep the same CRT capacity check.
        if (width < 256 || width > 262144)
            return (Profile){0};
        return select_profile(width, width, TRUNCATED, 0, true);
    }
    if (width < CYCLIC_MIN_LIMBS || width > CYCLIC_MAX_LIMBS || (width & (width - 1)))
        return (Profile){0};
    return (Profile){width, width, width, 64, CYCLIC_PRIMES};
}

size_t vector_prepared_rows(size_t width, bool cyclic) {
    Profile profile = prepared_profile(width, cyclic);
    return profile.count * profile.n;
}

static void recover_cyclic(const Plan *plan, uint64_t *out) {
    size_t n = plan->profile.n;
    u128 carry = 0;
    for (size_t row = 0; row < n; row += 4) {
        double digits[CYCLIC_PRIMES][4];
        recover_digits(plan, row, digits);
        for (size_t j = 0; j < 4; j++) {
            // Evaluate (digit2 * p1 + digit1) * p0 + digit0 in Horner
            // form. The reconstructed coefficient can exceed 128 bits.
            u128 upper = (u128)(uint64_t)digits[2][j] * primes[1].modulus
                         + (uint64_t)digits[1][j];
            u128 lo = (u128)(uint64_t)upper * primes[0].modulus + (uint64_t)digits[0][j];
            u128 hi = (upper >> 64) * primes[0].modulus + (lo >> 64);
            u128 sum = (uint64_t)lo + carry;
            out[row + j] = (uint64_t)sum;
            carry = hi + (sum >> 64);
        }
    }
    // B^n is one modulo B^n-1. Fold the final carry into the low limbs.
    // Either zero representation is valid for the caller's subtraction.
    while (carry) {
        for (size_t j = 0; carry && j < n; j++) {
            u128 sum = (uint64_t)carry + (u128)out[j];
            out[j] = (uint64_t)sum;
            carry = (carry >> 64) + (sum >> 64);
        }
    }
}

void vector_prepare(const uint64_t *words, size_t len, size_t width, bool cyclic, double *data) {
    Profile profile = prepared_profile(width, cyclic);
    size_t n = profile.n;
    size_t points = cyclic ? n : transform_points(profile, TRUNCATED);
    size_t coefficients = cyclic ? len : profile.nb;
    Plan plan = initialize_plan(profile, TRUNCATED, operator_tables(profile), data, NULL,
                                data + profile.count * n);
    pack_rows(words, len, data, coefficients, &plan);
    for (unsigned i = 0; i < profile.count; i++) {
        const Field *f = &plan.fields[i];
        double *row = data + i * n;
        forward_prefix(row, n, round_up(coefficients, 4), points, f);
        Vec scale = _mm256_set1_pd(f->inv_length);
        Vec p = _mm256_set1_pd(f->p), r = _mm256_set1_pd(f->reciprocal);
        for (size_t j = 0; j < points; j += 4)
            _mm256_storeu_pd(row + j, mul(_mm256_loadu_pd(row + j), scale, p, r));
    }
}

void vector_prepared_product(const uint64_t *words, size_t len, size_t width, bool cyclic,
                             const double *data, double *rows, uint64_t *out) {
    Profile profile = prepared_profile(width, cyclic);
    size_t n = profile.n;
    size_t points = cyclic ? n : transform_points(profile, TRUNCATED);
    size_t coefficients = cyclic ? len : profile.na;
    Plan plan = plan_with_roots(profile, TRUNCATED, operator_tables(profile), rows, NULL,
                                data + profile.count * n);
    pack_rows(words, len, rows, coefficients, &plan);
    for (unsigned i = 0; i < profile.count; i++) {
        const Field *f = &plan.fields[i];
        double *row = rows + i * n;
        forward_prefix(row, n, round_up(coefficients, 4), points, f);
        Vec p = _mm256_set1_pd(f->p), r = _mm256_set1_pd(f->reciprocal);
        for (size_t j = 0; j < points; j += 4) {
            Vec fixed = _mm256_loadu_pd(data + i * n + j);
            _mm256_storeu_pd(row + j, mul(_mm256_loadu_pd(row + j), fixed, p, r));
        }
        if (points < n) {
            memset(row + points, 0, (n - points) * sizeof(double));
            inverse_prefix(row, n, points, f);
        } else {
            blocked_transform(row, n, f, true);
        }
    }
    if (cyclic)
        recover_cyclic(&plan, out);
    else
        recover(&plan, out, 2 * width);
}
#endif
