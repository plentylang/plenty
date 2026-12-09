#include <stdint.h>

// Object-code control for the checksum loop. The slow call may yield and
// reload the activation budget before returning to this frame.
extern void slow(void);

uint64_t charge_loop(uint64_t value, uint64_t count, int64_t *remaining) {
    for (uint64_t i = 0; i < count; ++i) {
        if (remaining) {
            if (*remaining > 1) {
                --*remaining;
            } else {
                slow();
            }
        }
        value = (value ^ (value >> 27)) * UINT64_C(2685821657736338717);
    }
    return value;
}
