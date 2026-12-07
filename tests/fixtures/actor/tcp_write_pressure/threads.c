// The peer withholds every read until the controller sees a parked writer.
// All socket operations, including short writes and EAGAIN, use real TCP.
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <assert.h>
#include <errno.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <sys/eventfd.h>
#include <sys/socket.h>
#include <unistd.h>

extern int __real_accept4(int, struct sockaddr *, socklen_t *, int);
extern ssize_t __real_send(int, const void *, size_t, int);
extern int __real_close(int);

static int peer, observed;
static _Atomic int accepted = -1;
static pthread_t acceptor, writer;
static size_t sent, received;
static bool short_write, blocked, completed, closed;

__attribute__((constructor)) static void bound_test(void) { alarm(30); }

void pressure_connect(uint16_t port) {
    acceptor = pthread_self();
    sent = received = 0;
    short_write = blocked = completed = closed = false;
    observed = eventfd(0, EFD_CLOEXEC);
    assert(observed >= 0);
    peer = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
    assert(peer >= 0);
    int window = 8192;
    assert(setsockopt(peer, SOL_SOCKET, SO_RCVBUF, &window, sizeof(window)) == 0);
    struct sockaddr_in addr = {.sin_family = AF_INET, .sin_port = htons(port),
                               .sin_addr.s_addr = htonl(INADDR_LOOPBACK)};
    assert(connect(peer, (struct sockaddr *)&addr, sizeof(addr)) == 0);
}

int __wrap_accept4(int listener, struct sockaddr *addr, socklen_t *len, int flags) {
    int fd = __real_accept4(listener, addr, len, flags);
    assert(fd >= 0 && pthread_equal(pthread_self(), acceptor));
    int buffer = 32768;
    assert(setsockopt(fd, SOL_SOCKET, SO_SNDBUF, &buffer, sizeof(buffer)) == 0);
    atomic_store(&accepted, fd);
    return fd;
}

void pressure_begin_write(void) {
    writer = pthread_self();
    assert(!pthread_equal(writer, acceptor));
}

ssize_t __wrap_send(int fd, const void *buf, size_t length, int flags) {
    ssize_t count = __real_send(fd, buf, length, flags);
    int saved = errno;
    if (fd == atomic_load(&accepted)) {
        assert(pthread_equal(writer, pthread_self()));
        if (count > 0) {
            short_write |= (size_t)count < length;
            sent += (size_t)count;
        } else if (count < 0 && (saved == EAGAIN || saved == EWOULDBLOCK)) {
            blocked = true;
        }
    }
    errno = saved;
    return count;
}

void pressure_observe_park(uint64_t key) {
    assert(pthread_equal(writer, pthread_self()));
    assert(short_write && blocked && !completed);
    int result;
    do { result = eventfd_write(observed, key + 1); } while (result < 0 && errno == EINTR);
    assert(result == 0);
}

uint64_t pressure_await_park(void) {
    eventfd_t value;
    int result;
    do { result = eventfd_read(observed, &value); } while (result < 0 && errno == EINTR);
    assert(result == 0 && value > 0);
    return value - 1;
}

void pressure_end_write(void) {
    assert(pthread_equal(writer, pthread_self()));
    completed = true;
}

int __wrap_close(int fd) {
    if (fd == atomic_load(&accepted)) {
        assert(pthread_equal(writer, pthread_self()) && !closed);
        closed = true;
        atomic_store(&accepted, -1);
    }
    return __real_close(fd);
}

void pressure_drain(void) {
    uint8_t bytes[8192];
    for (;;) {
        ssize_t count = read(peer, bytes, sizeof(bytes));
        if (count < 0 && errno == EINTR) continue;
        if (count == 0) break;
        assert(count > 0);
        for (ssize_t i = 0; i < count; ++i, ++received) {
            assert(bytes[i] == (uint8_t)(received ^ (received >> 8) ^ (received >> 16)));
        }
    }
}

void pressure_verify(bool abandon) {
    assert(closed && completed == !abandon);
    assert(received == sent && sent > 0);
    assert(abandon ? sent < 524288 : sent == 524288);
    assert(__real_close(observed) == 0);
    assert(__real_close(peer) == 0);
}
