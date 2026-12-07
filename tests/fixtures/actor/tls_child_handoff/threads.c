#define _GNU_SOURCE
#include <assert.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <sys/socket.h>
#include <unistd.h>

extern int __real_accept4(int, struct sockaddr *, socklen_t *, int);
extern int __real_close(int);
extern int64_t __real_plenty_actor_heap(int64_t, int64_t);

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed = PTHREAD_COND_INITIALIZER;
static pthread_t parent;
static bool released, armed_trap;
static int scenario, next_tag, trapped, guard;
static int targets[2] = {-1, -1};
static _Thread_local bool worker;
static struct admission {
    uint16_t port;
    uint64_t address;
    bool connected, accepted, built, started, success, closed;
} admissions[2];

__attribute__((constructor)) static void init(void) {
    alarm(45);
    guard = open("/dev/null", O_RDONLY | O_CLOEXEC);
    assert(guard >= 0);
    for (int i = 0; i < 2; i++) {
        targets[i] = fcntl(guard, F_DUPFD_CLOEXEC, 64);
        assert(targets[i] >= 64);
    }
}

int64_t __wrap_plenty_actor_heap(int64_t op, int64_t value) {
    int64_t result = __real_plenty_actor_heap(op, value);
    if (op == 28 && result >= 0) worker = true; // op_worker_enter
    if (op == 29) worker = false;                // op_worker_leave
    return result;
}

void handoff_setup(int64_t mode) {
    scenario = (int)mode;
    trapped = 0;
    released = armed_trap = false;
    for (int i = 0; i < 2; i++) admissions[i] = (struct admission){0};
}

void handoff_offer(int64_t tag, uint16_t port) {
    pthread_mutex_lock(&lock);
    assert(worker && (tag == 0 || tag == 1) && port);
    if (tag == 0) parent = pthread_self();
    assert(pthread_equal(parent, pthread_self()));
    next_tag = (int)tag;
    admissions[tag].port = port;
    pthread_cond_broadcast(&changed);
    while (!admissions[tag].connected) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
}

uint16_t handoff_port(int64_t tag) {
    pthread_mutex_lock(&lock);
    while (!admissions[tag].port) pthread_cond_wait(&changed, &lock);
    uint16_t port = admissions[tag].port;
    pthread_mutex_unlock(&lock);
    return port;
}

void handoff_connected(int64_t tag) {
    pthread_mutex_lock(&lock);
    admissions[tag].connected = true;
    pthread_cond_broadcast(&changed);
    pthread_mutex_unlock(&lock);
}

int __wrap_accept4(int fd, struct sockaddr *addr, socklen_t *len, int flags) {
    int accepted = __real_accept4(fd, addr, len, flags);
    assert(accepted >= 0 && worker && pthread_equal(parent, pthread_self()));
    struct admission *entry = &admissions[next_tag];
    assert(entry->connected && !entry->accepted);
    entry->accepted = true;
    int target = targets[next_tag];
    assert(dup3(accepted, target, O_CLOEXEC) == target);
    assert(__real_close(accepted) == 0);
    return target;
}

void handoff_built(int64_t tag, uint64_t address, int64_t before, int64_t after) {
    struct admission *entry = &admissions[tag];
    assert(after > before && worker && pthread_equal(parent, pthread_self()));
    assert(entry->accepted && !entry->built);
    entry->built = true;
    entry->address = address;
}

void handoff_started(int64_t tag, uint64_t address) {
    struct admission *entry = &admissions[tag];
    assert(worker && !pthread_equal(parent, pthread_self()));
    assert(entry->built && !entry->started && address == entry->address);
    entry->started = true;
}

void handoff_release(int64_t live) {
    pthread_mutex_lock(&lock);
    assert(worker && pthread_equal(parent, pthread_self()) && live == 3);
    assert(admissions[0].built && admissions[1].built && !released);
    released = true;
    pthread_cond_broadcast(&changed);
    pthread_mutex_unlock(&lock);
}

void handoff_await_release(void) {
    pthread_mutex_lock(&lock);
    while (!released) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
}

void handoff_success(int64_t tag) {
    struct admission *entry = &admissions[tag];
    assert(worker && !pthread_equal(parent, pthread_self()));
    assert(entry->started && !entry->success && scenario == 0);
    entry->success = true;
}

void handoff_armed_trap(void) {
    assert(worker && !pthread_equal(parent, pthread_self()));
    assert(scenario == 1 && admissions[0].started && !armed_trap);
    armed_trap = true;
}

void handoff_trapped(void) {
    assert(worker && pthread_equal(parent, pthread_self()));
    assert(scenario == 1 && armed_trap && trapped++ == 0);
}

int __wrap_close(int fd) {
    for (int i = 0; i < 2; i++) {
        if (fd != targets[i]) continue;
        struct admission *entry = &admissions[i];
        assert(worker && !pthread_equal(parent, pthread_self()));
        assert(entry->built && !entry->closed);
        entry->closed = true;
        // Atomically close the accepted socket and occupy its old number.
        // Another close is observable even if other threads open files.
        assert(dup3(guard, fd, O_CLOEXEC) == fd);
        return 0;
    }
    return __real_close(fd);
}

void handoff_verify(void) {
    for (int i = 0; i < 2; i++) {
        struct admission *entry = &admissions[i];
        bool admitted = i == 0 || scenario == 0;
        assert(entry->accepted == admitted && entry->built == admitted);
        assert(entry->closed == admitted && entry->started == (admitted && scenario != 2));
        assert(entry->success == (scenario == 0));
    }
    assert(released == (scenario == 0) && trapped == (scenario == 1));
}
