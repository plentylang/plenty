// Isolate the destructor-only state transition. The caller supplies the
// hook with the nested-drop and caller-context handling it needs.
#include <stdint.h>
struct owner {
    uint64_t slot[2], state[2], storage[4];
};
void release(struct owner *owner, void (*hook)(void *)) {
    if (!owner) return;
    uint64_t state = owner->state[0];
    if (state >= 2) {
        owner->state[0] = state - 2;
    } else if (state == 1) {
        owner->state[0] = 0;
        hook(owner->slot);
    }
}
