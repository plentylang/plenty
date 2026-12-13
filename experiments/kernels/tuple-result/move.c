// Isolate the final move in decode on 64-bit targets. The caller supplies
// storage for the tuple. The low bit in each tag selects Err or Some.
#include <stdint.h>
#include <string.h>

typedef struct { uintptr_t word; uint64_t tags; } Value;
typedef struct { Value count, option; unsigned char head[224]; } Pair;

Value move_result(Value result, Pair *to) {
    if (result.word && !(result.tags & 1)) {
        memmove(to, (void *)result.word, sizeof *to);
        if (to->option.word && (to->option.tags & 1))
            to->option.word = (uintptr_t)to->head;
        result.word = (uintptr_t)to;
    }
    return result;
}
