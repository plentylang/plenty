#define _GNU_SOURCE
#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <unistd.h>

/* The generated callback uses the ordinary serial Stage entry points on all
 * three threads. Only the two fresh worker threads enter the native scope. */
extern int64_t probe_stage(int64_t);
extern int64_t plenty_actor_heap(int64_t op, int64_t arg);
enum { HEAP_DISCARD = 1, HEAP_USED = 2, MAX_HEAPS = 1024 };
static int slots[3];
extern int64_t plenty_actor_worker_scope(int64_t (*entry)(int64_t), int64_t);
static pthread_t workers[2];
static pthread_barrier_t armed, parked, retired;
static _Thread_local int tracked = -1;
static _Thread_local unsigned closes;

int __real_close(int);
int __wrap_close(int fd) {
    if (fd == tracked) ++closes;
    return __real_close(fd);
}

static void meet(pthread_barrier_t *barrier) {
    int status = pthread_barrier_wait(barrier);
    assert(status == 0 || status == PTHREAD_BARRIER_SERIAL_THREAD);
}

static void *run(void *arg) {
    assert(plenty_actor_worker_scope(probe_stage, (intptr_t)arg) == 0);
    return NULL;
}

void probe_launch(void) {
    assert(pthread_barrier_init(&armed, NULL, 3) == 0);
    assert(pthread_barrier_init(&parked, NULL, 3) == 0);
    assert(pthread_barrier_init(&retired, NULL, 3) == 0);
    for (intptr_t role = 1; role <= 2; ++role)
        assert(pthread_create(&workers[role - 1], NULL, run, (void *)role) == 0);
}

bool probe_open(int64_t fd) {
    return fcntl((int)fd, F_GETFD) >= 0;
}

/* A test-only rendezvous inside the three live guarded stacks. */
void probe_armed(int64_t role, int64_t fd) {
    assert(tracked == -1 && probe_open(fd));
    tracked = (int)fd;
    int own = 0;
    while (own < MAX_HEAPS && plenty_actor_heap(HEAP_USED, own) < 0) ++own;
    assert(own < MAX_HEAPS);
    slots[role] = own;
    meet(&armed);
    for (int other = 0; other < 3; ++other) {
        if (role == other) continue;
        assert(own != slots[other]);
        assert(plenty_actor_heap(HEAP_USED, slots[other]) == -1);
        assert(plenty_actor_heap(HEAP_DISCARD, slots[other]) == -1);
    }
    if (role == 1) meet(&parked);
}

/* Healthy schedulers reach this with their activations parked. */
void probe_parked(void) {
    assert(closes == 0 && probe_open(tracked));
    meet(&parked);
    meet(&retired);
    assert(closes == 0 && probe_open(tracked));
}

/* Between stage operations on the trapping worker, before any new opens. */
void probe_retired(void) {
    assert(closes == 1 && !probe_open(tracked) && errno == EBADF);
    tracked = -1;
    meet(&retired);
}

void probe_finished(void) {
    assert(closes == 1);
    tracked = -1;
    closes = 0;
}

void probe_join(void) {
    for (int i = 0; i < 2; ++i) assert(pthread_join(workers[i], NULL) == 0);
    assert(pthread_barrier_destroy(&retired) == 0);
    assert(pthread_barrier_destroy(&parked) == 0);
    assert(pthread_barrier_destroy(&armed) == 0);
}
