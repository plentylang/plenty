// Keep a sentinel at the same descriptor number between accepted streams.
// A second close after retirement would close the sentinel and fail here.
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdint.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <unistd.h>

extern int __real_accept4(int, struct sockaddr *, socklen_t *, int);
extern int __real_close(int);
static pthread_t controller, parent;
static int guard, target, peer, accepts, closes, starts;
static int64_t mode;
static int kernel_limit_first;

__attribute__((constructor)) static void setup(void) {
    alarm(30);
    controller = pthread_self();
    // Prefer exercising actor cleanup saturation. Under a smaller hard limit
    // the same retry must also work after a real kernel EMFILE.
    struct rlimit files;
    assert(getrlimit(RLIMIT_NOFILE, &files) == 0);
    kernel_limit_first = files.rlim_max < 4200;
    if (files.rlim_cur < 4200) {
        files.rlim_cur = kernel_limit_first ? files.rlim_max : 4200;
        assert(setrlimit(RLIMIT_NOFILE, &files) == 0);
    }
    guard = open("/dev/null", O_RDONLY | O_CLOEXEC);
    assert(guard >= 0);
    target = fcntl(guard, F_DUPFD_CLOEXEC, 64);
    assert(target >= 64);
}

void handoff_queue_peer(uint16_t port, int64_t scenario) {
    parent = pthread_self();
    assert(!pthread_equal(parent, controller));
    mode = scenario;
    accepts = closes = starts = 0;
    peer = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
    assert(peer >= 0);
    struct sockaddr_in addr = {.sin_family = AF_INET, .sin_port = htons(port),
                               .sin_addr.s_addr = htonl(INADDR_LOOPBACK)};
    assert(connect(peer, (struct sockaddr *)&addr, sizeof(addr)) == 0);
    if (mode == 2 || mode == 4) assert(write(peer, "X", 1) == 1);
}

int __wrap_accept4(int fd, struct sockaddr *addr, socklen_t *len, int flags) {
    assert(pthread_equal(parent, pthread_self()));
    int accepted = __real_accept4(fd, addr, len, flags);
    if (accepted < 0) {
        assert(kernel_limit_first && mode == 4 && errno == EMFILE);
        return -1;
    }
    assert(accepted != target && accepts++ == 0);
    assert(dup3(accepted, target, O_CLOEXEC) == target);
    assert(__real_close(accepted) == 0);
    return target;
}

void handoff_child_started(void) {
    assert(!pthread_equal(parent, pthread_self()));
    assert(!pthread_equal(controller, pthread_self()));
    assert(starts++ == 0 && mode != 0 && mode != 3);
}

int __wrap_close(int fd) {
    if (fd != target) return __real_close(fd);
    assert(accepts == 1 && closes++ == 0);
    assert(!pthread_equal(controller, pthread_self()));
    assert((pthread_equal(parent, pthread_self()) != 0) == (mode == 0));
    int result = __real_close(fd);
    assert(result == 0);
    assert(fcntl(guard, F_DUPFD_CLOEXEC, target) == target);
    return result;
}

void handoff_verify(int64_t scenario) {
    assert(pthread_equal(controller, pthread_self()) && mode == scenario);
    assert(accepts == 1 && closes == 1);
    assert(starts == (mode != 0 && mode != 3));
    char byte;
    if (mode == 2 || mode == 4) assert(read(peer, &byte, 1) == 1 && byte == 'X');
    assert(read(peer, &byte, 1) == 0);
    assert(__real_close(peer) == 0);
}
