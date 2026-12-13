#include <stdint.h>
#include <stdio.h>

static const uint8_t invalid[256] = {
    1,1,1,1,1,1,1,1,1,0,1,1,1,1,1,1,
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
    [127] = 1,
};

__attribute__((noipa))
int64_t scan(const uint8_t *data, int64_t n) {
    for (int64_t i = 0; i < n; ++i)
        if (invalid[data[i]]) return i;
    return -1;
}

int main(void) {
    const uint8_t data[] = "Test/1.0 (Linux x86_64)\r";
    int64_t sum = 0;
    for (int i = 0; i < 1000000; ++i)
        sum += scan(data, sizeof data - 1);
    printf("%ld\n", (long)sum);
}
