// Isolate one relocation-free record transfer, including initialization state
// and the array field's tail padding. The pointers may alias.
#include <stdint.h>
struct block { uint64_t state[2], storage[4]; };
void move(struct block *out, const struct block *in) {
    if (in) *out = *in;
}
