// Diagnostic for the single-worker loopback benchmark on x86-64 GNU/Linux.
// The driver enables recording after warmup and reads the mapping after
// shutdown. Each successful trial must have exactly one receive and one
// send per request in that order. See native.py for the shared layout.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/epoll.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/uio.h>
#include <time.h>
#include <unistd.h>

struct trace {
    _Atomic uint32_t enabled, count;
    uint64_t events[4 * 64 * 1000];
};
static struct trace *log_buffer;
static _Thread_local unsigned polled;
static __typeof__(epoll_wait) *next_epoll_wait;
static __typeof__(sendmsg) *next_sendmsg;
static __typeof__(recv) *next_recv;
static __typeof__(send) *next_send;
static __typeof__(writev) *next_writev;

__attribute__((constructor)) static void init(void) {
    next_epoll_wait = dlsym(RTLD_NEXT, "epoll_wait");
    next_sendmsg = dlsym(RTLD_NEXT, "sendmsg");
    next_recv = dlsym(RTLD_NEXT, "recv");
    next_send = dlsym(RTLD_NEXT, "send");
    next_writev = dlsym(RTLD_NEXT, "writev");
    const char *path = getenv("PLENTY_PHASE_LOG");
    if (!path || !next_epoll_wait || !next_sendmsg || !next_recv || !next_send || !next_writev)
        abort();
    int fd = open(path, O_RDWR);
    if (fd < 0)
        abort();
    log_buffer = mmap(NULL, sizeof(struct trace), PROT_READ | PROT_WRITE,
                      MAP_SHARED, fd, 0);
    close(fd);
    if (log_buffer == MAP_FAILED)
        abort();
}

enum event { RECEIVE, RECEIVED, SEND, SENT };

static inline void stamp(enum event kind) {
    if (!atomic_load_explicit(&log_buffer->enabled, memory_order_relaxed))
        return;
    int saved = errno;
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    unsigned pos = atomic_fetch_add_explicit(&log_buffer->count, 1, memory_order_relaxed);
    if (pos < sizeof(log_buffer->events) / sizeof(uint64_t)) {
        uint64_t ns = t.tv_sec * 1000000000ULL + t.tv_nsec;
        log_buffer->events[pos] = (ns << 3) | polled | kind;
        polled = 0;
    }
    errno = saved;
}

// Only the receiving worker's own waits count. Mark its next socket event
// without taking any additional timestamps.
int epoll_wait(int fd, struct epoll_event *events, int count, int timeout) {
    polled = 4;
    return next_epoll_wait(fd, events, count, timeout);
}

ssize_t recv(int fd, void *data, size_t len, int flags) {
    stamp(RECEIVE);
    ssize_t result = next_recv(fd, data, len, flags);
    stamp(RECEIVED);
    return result;
}

ssize_t send(int fd, const void *data, size_t len, int flags) {
    stamp(SEND);
    ssize_t result = next_send(fd, data, len, flags);
    stamp(SENT);
    return result;
}

ssize_t sendmsg(int fd, const struct msghdr *msg, int flags) {
    stamp(SEND);
    ssize_t result = next_sendmsg(fd, msg, flags);
    stamp(SENT);
    return result;
}

ssize_t writev(int fd, const struct iovec *iov, int count) {
    stamp(SEND);
    ssize_t result = next_writev(fd, iov, count);
    stamp(SENT);
    return result;
}
