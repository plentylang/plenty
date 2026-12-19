// Lower bound for batch_cost.py's reuse-box loop, with the same 16-byte
// header, 16-byte slot, alignment, failure check and observable payload.
#include <stdint.h>
#include <stdlib.h>

struct Box {
    uint64_t refs, destroy, low, high;
};
_Static_assert(sizeof(struct Box) == 32, "box layout");

__attribute__((noinline, noclone))
static int job(unsigned char *base, size_t *end, size_t n) {
    for (size_t i = 0; i < n; ++i) {
        if (*end < 64 + sizeof(struct Box)) return 1;
        *end = (*end - sizeof(struct Box)) & ~(size_t)15;
        struct Box *x = (struct Box *)(base + *end);
        *x = (struct Box){UINT64_MAX, 0, i, 0};
        // Keep the writes and the read that verifies the result. A plain
        // round trip through a temporary disappears under optimization.
        __asm__ volatile ("" : "+m"(*x) : : "memory");
        if (x->low != i) return 1;
    }
    return 0;
}

int main(void) {
    const size_t total = 64 + 131072;
    unsigned char *base = calloc(1, total);
    if (!base) return 1;
    int status = 0;
    for (size_t i = 0; i < 4000; ++i) {
        size_t end = total;
        if ((status = job(base, &end, 512))) break;
    }
    free(base);
    return status;
}
