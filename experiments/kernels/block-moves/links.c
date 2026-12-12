// The pool stores three consecutive signed words per free block.
// Isolate the head path (removing the tail needs no slot repair).
#include <stdint.h>

void keep(int64_t *links, int64_t *heads, int64_t group, int64_t at) {
    int64_t head = heads[group];
    links[3 * at] = group;
    links[3 * at + 1] = -1;
    links[3 * at + 2] = head;
    if (head >= 0) links[3 * head + 1] = at;
    heads[group] = at;
}

void take(int64_t *links, int64_t *heads, int64_t group, int64_t at) {
    int64_t next = links[3 * at + 2];
    heads[group] = next;
    if (next >= 0) links[3 * next + 1] = -1;
}
