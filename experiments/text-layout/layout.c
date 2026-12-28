// Linux, 64-bit little-endian. Compile with INLINE=7, 15, 23 or 0 (borrow).
#define _POSIX_C_SOURCE 200809L
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

enum { ROWS = 200000 };
typedef unsigned char Byte;

typedef struct {
    _Atomic uint64_t refs;
    void (*destroy)(void *);
    uint64_t bytes, scalars;
    Byte data[];
} Text;

// Match the three 16-byte slots of list[Row]. A 24-byte value needs a
// second field slot. For a borrow, store the offset into a fixed-width input.
typedef struct {
    void *record;
    uint64_t reserved;
    uint64_t id, padding;
    _Alignas(16) union {
        Byte data[INLINE + 1];
        Text *heap;
        size_t offset;
    } label;
} Row;

_Static_assert(sizeof(Text) == 32, "Plenty Text header");
_Static_assert(sizeof(Row) == (INLINE == 23 ? 64 : 48), "row stride");

static size_t allocations, retained;

static void *allocate(size_t bytes) {
    void *p = malloc(bytes);
    if (!p) {
        perror("malloc");
        exit(1);
    }
    allocations++;
    retained += bytes;
    return p;
}

static Text *owner(const Byte *source, size_t width) {
    Text *t = allocate(sizeof(Text) + ((width + 7) & ~(size_t)7));
    atomic_init(&t->refs, 1);
    t->destroy = free;
    t->bytes = width;
    // The only non-ASCII scalar in an input is a leading two-byte é.
    t->scalars = width - (source[0] == 0xc3);
    memcpy(t->data, source, width);
    return t;
}

static void release(Text *text) {
    if (atomic_load_explicit(&text->refs, memory_order_relaxed) == 1 ||
        atomic_fetch_sub_explicit(&text->refs, 1, memory_order_release) == 1) {
        atomic_thread_fence(memory_order_acquire);
        text->destroy(text);
    }
}

static uint64_t now(clockid_t clock) {
    struct timespec t;
    if (clock_gettime(clock, &t)) exit(1);
    return t.tv_sec * 1000000000ULL + t.tv_nsec;
}

static size_t peak_kib(void) {
    // VmHWM describes this executable, excluding the runner before exec.
    FILE *f = fopen("/proc/self/status", "r");
    char line[256];
    size_t peak = 0;
    if (!f) exit(1);
    while (fgets(line, sizeof line, f))
        if (sscanf(line, "VmHWM: %zu", &peak) == 1) break;
    fclose(f);
    if (!peak) exit(1);
    return peak;
}

static void label(Byte *out, size_t width, size_t key) {
    if (!width) return;
    memset(out, 'a', width);
    if (key % 2) memcpy(out, "\xc3\xa9", 2);
    // 26^5 distinct suffixes, even at the seven-byte boundary.
    for (int i = 0; i < 5; i++) {
        out[width - 1 - i] = 'a' + key % 26;
        key /= 26;
    }
}

int main(int argc, char **argv) {
    if (argc != 3) return 1;
    const int shared = strcmp(argv[1], "shared") == 0;
    const int unique = strcmp(argv[1], "unique") == 0;
    if (!shared && !unique && strcmp(argv[1], "repeat")) return 1;
    char *end;
    size_t width = strtoul(argv[2], &end, 10);
    if (!*argv[2] || *end || width > 96 || (width && width < 7) || (shared && width != 96) ||
        (unique && !width))
        return 1;

    size_t count = shared ? 1 : ROWS;
    Byte *input = allocate(count * width + 1);
    for (size_t i = 0; i < count; i++)
        label(input + i * width, width, unique ? i : i % 8);
    // The same prebuilt source stays live for all variants.
    allocations = retained = 0;
    uint64_t start = now(CLOCK_MONOTONIC);
    uint64_t cpu = now(CLOCK_PROCESS_CPUTIME_ID);
    Row *rows = allocate(ROWS * sizeof(Row));
    Text *common = INLINE && shared ? owner(input, width) : NULL;
    for (size_t i = 0; i < ROWS; i++) {
        Row *row = &rows[i];
        row->record = &row->id;
        row->id = i;
        size_t offset = shared ? 0 : i * width;
        if (!INLINE) {
            row->label.offset = offset;
        } else if (common) {
            atomic_fetch_add_explicit(&common->refs, 1, memory_order_relaxed);
            row->label.heap = common;
        } else if (width <= INLINE) {
            row->label.data[0] = (Byte)((width << 1) | 1);
            memcpy(row->label.data + 1, input + offset, width);
        } else {
            row->label.heap = owner(input + offset, width);
        }
    }

    uint64_t checksum = 0;
    for (size_t i = 0; i < ROWS; i++) {
        const Row *row = &rows[i];
        const Byte *data;
        size_t n;
        if (!INLINE) {
            data = input + row->label.offset;
            n = width;
        } else if (row->label.data[0] & 1) {
            data = row->label.data + 1;
            n = row->label.data[0] >> 1;
        } else {
            data = row->label.heap->data;
            n = row->label.heap->bytes;
        }
        uint64_t sum = row->id;
        for (size_t j = 0; j < n; j++)
            sum = sum * 33 + data[j];
        checksum += sum;
    }
    if (INLINE) {
        for (size_t i = 0; i < ROWS; i++)
            if (!(rows[i].label.data[0] & 1)) release(rows[i].label.heap);
        if (common) release(common);
    }
    free(rows);
    cpu = now(CLOCK_PROCESS_CPUTIME_ID) - cpu;
    uint64_t elapsed = now(CLOCK_MONOTONIC) - start;
    free(input);
    printf("%zu %zu %zu %zu %lu %lu %lu\n", sizeof(Row), allocations, retained, peak_kib(),
           elapsed, cpu, checksum);
}
