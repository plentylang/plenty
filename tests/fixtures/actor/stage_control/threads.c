// Admit only the fresh test threads to the private actor worker scope.
// The real scoped-thread trampoline retains its normal storage and return ABI.
#define _GNU_SOURCE
#include <assert.h>
#include <errno.h>
#include <poll.h>
#include <pthread.h>
#include <stdint.h>
#include <signal.h>
#include <stdatomic.h>
#include <unistd.h>

extern int64_t plenty_actor_worker_scope(int64_t (*entry)(int64_t), int64_t);
typedef void *(*thread_entry)(void *);
extern int __real_pthread_create(pthread_t *, const pthread_attr_t *,
                                 thread_entry, void *);
static struct launch { thread_entry entry; void *input; } launches[128];
static unsigned launched;
static pthread_barrier_t overlap;

__attribute__((constructor)) static void setup(void) {
    alarm(20);
    assert(pthread_barrier_init(&overlap, NULL, 2) == 0);
}

static int64_t call_thread(int64_t value) {
    struct launch *job = (void *)(intptr_t)value;
    return (intptr_t)job->entry(job->input);
}

static void *guarded(void *input) {
    return (void *)(intptr_t)plenty_actor_worker_scope(call_thread, (intptr_t)input);
}

int __wrap_pthread_create(pthread_t *thread, const pthread_attr_t *attr,
                          thread_entry entry, void *input) {
    assert(launched < sizeof launches / sizeof launches[0]);
    struct launch *job = &launches[launched++];
    *job = (struct launch){entry, input};
    return __real_pthread_create(thread, attr, guarded, job);
}

void control_overlap(void) {
    int result = pthread_barrier_wait(&overlap);
    assert(result == 0 || result == PTHREAD_BARRIER_SERIAL_THREAD);
}

enum gate { OFF, YIELDING, RETAINED, BEFORE_ARM, AFTER_ARM, MUST_NOT_SLEEP, OBSERVED };
static _Thread_local enum gate boundary;

void control_arm_boundary(int64_t mode) {
    assert(boundary == OFF && mode >= 0 && mode <= 3);
    boundary = (enum gate)(YIELDING + mode);
}

static void publish_at_gate(enum gate next) {
    boundary = next;
    control_overlap();
    control_overlap();
}

void control_finish_boundary(void) {
    assert(boundary == MUST_NOT_SLEEP || boundary == OBSERVED);
    boundary = OFF;
}

extern int __real_ppoll(struct pollfd *, nfds_t, const struct timespec *, const sigset_t *);
int __wrap_ppoll(struct pollfd *fds, nfds_t count, const struct timespec *timeout, const sigset_t *mask) {
    int result = __real_ppoll(fds, count, timeout, mask);
    if (boundary == BEFORE_ARM) {
        // next_ticket's immediate selector probe has found no events.
        assert(count == 2 && timeout && timeout->tv_sec == 0 && timeout->tv_nsec == 0 && result == 0);
        publish_at_gate(MUST_NOT_SLEEP);
    }
    return result;
}

static _Thread_local int armed;

void control_arm(void) {
    armed = 1;
}

void control_arm_slice(void) {
    armed = 2;
}

static _Thread_local int fail_wait;
void control_fail_wait(void) {
    fail_wait = 1;
}

void control_await_socket_poll(void) {
    armed = 3;
}

extern int __real_poll(struct pollfd *, nfds_t, int);
int __wrap_poll(struct pollfd *fds, nfds_t count, int timeout) {
    assert(boundary != MUST_NOT_SLEEP);
    if (boundary == AFTER_ARM) {
        assert(count == 2 && fds[1].fd >= 0 && timeout == -1);
        assert(__real_poll(fds, count, 0) == 0);
        publish_at_gate(OBSERVED);
        // A signal sent before the kernel wait must already be readable.
        int result = __real_poll(fds, count, 0);
        assert(result == 1 && (fds[0].revents & POLLIN));
        return result;
    }
    if (armed == 1 && count == 2 && fds[1].fd >= 0) {
        armed = 0;
        control_overlap();
        control_overlap();
    }
    if (armed == 3 && count == 2 && fds[1].fd >= 0) {
        armed = 0;
        control_overlap();
    }
    if (fail_wait && count == 2 && fds[1].fd >= 0) {
        fail_wait = 0;
        errno = EIO;
        return -1;
    }
    return __real_poll(fds, count, timeout);
}

extern int64_t __real_plenty_actor_heap(int64_t, int64_t);

int64_t __wrap_plenty_actor_heap(int64_t op, int64_t value) {
    if (fail_wait && op == 20) {
        fail_wait = 0;
        return -EIO;
    }
    // Between the empty check and poll, or on the scheduler after a checkpoint.
    if ((armed == 1 && op == 20) || (armed == 2 && op == 22)) {
        armed = 0;
        control_overlap();
        control_overlap();
    }
    int64_t result = __real_plenty_actor_heap(op, value);
    if ((boundary == YIELDING && op == 13 && result == 0) ||
        (boundary == RETAINED && op == 22)) {
        // The native suspension check, or the next scheduler iteration.
        publish_at_gate(OFF);
    }
    if (armed == 1 && op == 17) { // copy finished; commit has not acquired the directory
        armed = 0;
        control_overlap();
        control_overlap();
    }
    return result;
}

static _Thread_local int fail_admission;
void control_fail_child_admission(void) {
    fail_admission = 1;
}

extern int64_t __real_plenty_actor_admit_with_selector(int64_t, size_t, int64_t, int64_t, int64_t, size_t);
int64_t __wrap_plenty_actor_admit_with_selector(int64_t limit, size_t frame, int64_t budget, int64_t selector, int64_t key, size_t resident) {
    if (fail_admission) {
        fail_admission = 0;
        return -1;
    }
    return __real_plenty_actor_admit_with_selector(limit, frame, budget, selector, key, resident);
}

static _Thread_local int fail_wake;

void control_fail_wake(void) {
    fail_wake = 1;
}

extern int __real_eventfd(unsigned, int);
int __wrap_eventfd(unsigned initial, int flags) {
    if (fail_wake) {
        fail_wake = 0;
        errno = EMFILE;
        return -1;
    }
    return __real_eventfd(initial, flags);
}

static _Thread_local int constructing_worker;
static _Atomic unsigned child_drops;
void control_constructor_thread(void) {
    constructing_worker = 1;
}

void control_child_drop(uint8_t rollback) {
    assert(constructing_worker == !!rollback);
    atomic_fetch_add(&child_drops, 1);
}

int64_t control_child_drops(void) {
    return atomic_exchange(&child_drops, 0);
}

static _Atomic uint16_t port;
void control_publish_port(uint16_t value) { atomic_store(&port, value); }
uint16_t control_published_port(void) { return atomic_load(&port); }

static _Atomic uint8_t stop_enqueued;
uint8_t control_stop_enqueued(void) { return atomic_load(&stop_enqueued); }
void control_mark_stop_enqueued(void) { atomic_store(&stop_enqueued, 1); }

static _Atomic unsigned dropped_roles;
uint64_t control_thread_id(void) { return (uintptr_t)pthread_self(); }
void control_shutdown_drop(int64_t role, uint64_t owner) {
    assert(owner == control_thread_id() && role > 0 && role < 5);
    unsigned bit = 1u << role;
    assert(!(atomic_fetch_or(&dropped_roles, bit) & bit));
}
int64_t control_shutdown_drops(void) { return atomic_load(&dropped_roles); }
