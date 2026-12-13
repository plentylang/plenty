#include <stdint.h>
#include <stdio.h>

typedef struct {
    uint64_t tag, key, flags;
} Mail;

__attribute__((noinline)) static Mail make(uint64_t n) {
    return n & 1 ? (Mail){2, n, 0} : (Mail){1, n, n};
}

__attribute__((noinline)) static uint64_t value(Mail d) {
    switch (d.tag) {
    case 1:
        return d.key ^ d.flags;
    case 2:
        return d.key;
    default:
        return 0;
    }
}

int main(void) {
    uint64_t sum = 0;
    for (uint64_t n = 0; n < 1000000; n++)
        sum += value(make(n));
    printf("%llu\n", (unsigned long long)sum);
}
