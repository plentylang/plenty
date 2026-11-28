#include <stdio.h>
#include <stdlib.h>
#include <time.h>

#define VECTOR_STANDALONE
#include "../../../plenty-runtime/native/bigint_vector.c"

static void *allocate(size_t count, size_t size) {
    void *memory = calloc(count, size);
    assert(memory);
    return memory;
}

static Plan make_plan(Profile profile, Mode mode, bool dynamic_roots) {
    bool use_tables = false;
#ifdef VECTOR_ROOTS_HEADER
    if (!dynamic_roots && profile.n <= VECTOR_ROOT_LIMIT)
        use_tables = true;
#else
    (void)dynamic_roots;
#endif
    size_t n = profile.n;
    double *residues = allocate(profile.count * n, sizeof(double));
    double *right = allocate((mode >= PACKED ? profile.count : 1) * n, sizeof(double));
    double *roots = use_tables ? NULL : allocate(2 * profile.count * (n - 1), sizeof(double));
    return initialize_plan(profile, mode, use_tables, residues, right, roots);
}

static void free_plan(Plan *plan) {
    free(plan->root_storage);
    free(plan->residues);
    free(plan->right);
}

static uint64_t now_ns(void) {
    struct timespec value;
    clock_gettime(CLOCK_MONOTONIC, &value);
    return UINT64_C(1000000000) * value.tv_sec + value.tv_nsec;
}

static uint64_t *read_numbers(const char *path, size_t *len) {
    FILE *file = fopen(path, "r");
    assert(file);
    assert(!fseek(file, 0, SEEK_END));
    long size = ftell(file);
    assert(size > 0 && !fseek(file, 0, SEEK_SET));
    char *text = allocate((size_t)size + 1, 1);
    assert(fread(text, 1, size, file) == (size_t)size);
    fclose(file);
    *len = ((size_t)size + 15) / 16;
    uint64_t *result = allocate(*len, sizeof(uint64_t));
    for (size_t i = 0; i < *len; i++) {
        long start = size > 16 ? size - 16 : 0;
        result[i] = strtoull(text + start, NULL, 16);
        text[start] = 0;
        size = start;
    }
    free(text);
    return result;
}

int main(int argc, char **argv) {
    assert(argc >= 5);
    const char *modes[] = {"flat", "blocked", "packed", "truncated", "adaptive"};
    Mode mode = FLAT;
    while (mode <= ADAPTIVE && strcmp(argv[1], modes[mode]))
        mode++;
    assert(mode <= ADAPTIVE);
    unsigned repeats = strtoul(argv[4], NULL, 10);
    assert(repeats);
    bool exact = false, one_shot = false, dynamic_roots = false, list_profiles = false;
    bool tight_bound = false;
    unsigned forced_bits = 0;
    for (int i = 5; i < argc; i++) {
        if (!strcmp(argv[i], "exact"))
            exact = true;
        else if (!strcmp(argv[i], "--one-shot"))
            one_shot = true;
        else if (!strcmp(argv[i], "--dynamic-roots"))
            dynamic_roots = true;
        else if (!strcmp(argv[i], "--list-profiles"))
            list_profiles = true;
        else if (!strcmp(argv[i], "--tight-bound"))
            tight_bound = true;
        else if (!strcmp(argv[i], "--bits") && i + 1 < argc)
            forced_bits = strtoul(argv[++i], NULL, 10);
        else {
            fprintf(stderr, "unknown argument: %s\n", argv[i]);
            return 2;
        }
    }
    assert(!one_shot || (repeats == 1 && !exact));
    size_t na, nb;
    uint64_t *a = read_numbers(argv[2], &na), *b = read_numbers(argv[3], &nb);
    if (list_profiles) {
        for (size_t i = 0; i < PACKING_OPTIONS; i++) {
            Profile profile = packing_profile(na, nb, i, tight_bound);
            if (profile.n)
                printf("%u\n", profile.bits);
        }
        free(a);
        free(b);
        return 0;
    }
    uint64_t call_start = now_ns();
    Profile profile = select_profile(na, nb, mode, forced_bits, tight_bound);
    if (!profile.n) {
        fprintf(stderr, "unsupported packing profile\n");
        free(a);
        free(b);
        return 2;
    }
    uint64_t *output = allocate(na + nb, sizeof(uint64_t));
    uint64_t start = now_ns();
    Plan plan = make_plan(profile, mode, dynamic_roots);
    uint64_t setup = now_ns() - start;
    const char *roots = plan.root_storage ? "dynamic" : "static";
    start = now_ns();
    for (unsigned j = 0; j < repeats; j++)
        product(&plan, a, na, b, nb, output, mode);
    uint64_t elapsed = now_ns() - start;
    free_plan(&plan);
    size_t significant = na + nb;
    while (significant && !output[significant - 1])
        significant--;
    if (exact) {
        if (!significant)
            puts("0");
        else {
            printf("%lx", output[--significant]);
            while (significant)
                printf("%016lx", output[--significant]);
            puts("");
        }
        free(output);
    } else {
        unsigned bits = significant
                            ? 64 * (significant - 1) + 64 - __builtin_clzll(output[significant - 1])
                            : 0;
        free(output);
        if (one_shot)
            elapsed = now_ns() - call_start;
        printf("%lu %u\n", elapsed, bits * repeats);
        fprintf(stderr, "%u primes x %u bits, n=%zu, plan=%lu ns", profile.count,
                profile.bits, profile.n, setup);
        if (one_shot)
            fprintf(stderr, ", roots=%s", roots);
        fputc('\n', stderr);
    }
    free(a);
    free(b);
}
