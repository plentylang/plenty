#include <stdint.h>
#include <stdio.h>
#include <string.h>

__attribute__((noipa))
int64_t scan(const unsigned char *data, int64_t n) {
    const unsigned char *p = memchr(data, 103, n);
    return p ? p - data : -1;
}

int main(void) {
    const unsigned char data[] = "abcdefg";
    uint64_t sum = 0;
    for (int i = 0; i < 1000000; ++i)
        sum += scan(data, sizeof data - 1);
    printf("%lu\n", (unsigned long)sum);
}
