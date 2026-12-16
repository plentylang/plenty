#include <stdint.h>
#include <stdio.h>

static int digits(const uint8_t *p, int64_t n) {
    if (!n) return 0;
    for (int64_t j = 0; j < n; ++j)
        if (p[j] < '0' || p[j] > '9') return 0;
    return 1;
}

__attribute__((noinline))
int64_t count(const uint8_t *p, int64_t n) {
    int64_t total = 0;
    for (int64_t i = 0; i < 10000000; ++i) {
        int64_t start = i & 3;
        if (start + 3 > n) __builtin_trap();
        if (digits(p + start, 3)) ++total;
    }
    return total;
}

int main(void) {
    printf("%lld\n", (long long)count((const uint8_t *)"1234x6", 6));
    return 0;
}
