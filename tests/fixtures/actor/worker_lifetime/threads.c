// Count successful native starts and joins without replacing the worker entry.
#define _GNU_SOURCE
#include <assert.h>
#include <errno.h>
#include <dirent.h>
#include <pthread.h>
#include <stdint.h>
#include <stdatomic.h>
#include <unistd.h>

typedef void *(*thread_entry)(void *);
extern int __real_pthread_create(pthread_t *, const pthread_attr_t *,
                                 thread_entry, void *);
static pthread_barrier_t overlap;

__attribute__((constructor)) static void setup(void) {
    alarm(20);
    assert(pthread_barrier_init(&overlap, NULL, 2) == 0);
}

static int creates, joins, refuse_create, initial_fds;
static _Atomic int refuse_wake, refuse_selector, owner_drops;
static pthread_t controller, homes[2];

static int open_fds(void) {
    DIR *dir = opendir("/proc/self/fd");
    assert(dir);
    int count = 0;
    while (readdir(dir)) ++count;
    assert(closedir(dir) == 0);
    return count;
}

void control_setup_lifetime(int64_t create_after, int64_t wake_after, int64_t selector_after) {
    controller = pthread_self();
    creates = joins = 0;
    refuse_create = create_after;
    atomic_store(&refuse_wake, wake_after);
    atomic_store(&refuse_selector, selector_after);
    initial_fds = open_fds();
}

void control_lifetime_drop(int64_t role) {
    assert(role >= 0 && role < 3);
    assert(!pthread_equal(controller, pthread_self()));
    assert(pthread_equal(homes[role % 2], pthread_self()));
    atomic_fetch_add(&owner_drops, 1);
}

uint8_t control_verify_lifetime(int64_t count, int64_t drops) {
    return creates == count && joins == count && open_fds() == initial_fds &&
        atomic_load(&owner_drops) == drops;
}

extern int __real_pthread_join(pthread_t, void **);
int __wrap_pthread_join(pthread_t thread, void **value) {
    int status = __real_pthread_join(thread, value);
    if (status == 0) ++joins;
    return status;
}

int __wrap_pthread_create(pthread_t *thread, const pthread_attr_t *attr,
                          thread_entry entry, void *input) {
    if (creates == refuse_create) return EAGAIN;
    int status = __real_pthread_create(thread, attr, entry, input);
    if (status == 0) ++creates;
    return status;
}

void control_overlap(int64_t role) {
    assert(role >= 0 && role < 2);
    homes[role] = pthread_self();
    int result = pthread_barrier_wait(&overlap);
    assert(result == 0 || result == PTHREAD_BARRIER_SERIAL_THREAD);
}

extern int __real_eventfd(unsigned, int);
int __wrap_eventfd(unsigned initial, int flags) {
    if (atomic_fetch_sub(&refuse_wake, 1) == 0) {
        errno = EMFILE;
        return -1;
    }
    return __real_eventfd(initial, flags);
}

extern int __real_epoll_create1(int);
int __wrap_epoll_create1(int flags) {
    if (atomic_fetch_sub(&refuse_selector, 1) == 0) {
        errno = ENFILE;
        return -1;
    }
    return __real_epoll_create1(flags);
}
