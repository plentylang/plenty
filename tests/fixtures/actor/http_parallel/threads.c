#define _GNU_SOURCE
#include <arpa/inet.h>
#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/tcp.h>
#include <pthread.h>
#include <poll.h>
#include <stdint.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>

extern int __real_accept4(int, struct sockaddr *, socklen_t *, int);
extern int __real_close(int);
extern int __real_setsockopt(int, int, int, const void *, socklen_t);
extern ssize_t __real_send(int, const void *, size_t, int);
extern int64_t __real_plenty_actor_heap(int64_t, int64_t);

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed = PTHREAD_COND_INITIALIZER;
static _Thread_local bool worker;
static pthread_t clients, parent, slow_home;
static int guard, target[2] = {-1, -1}, listener = -1, peer;
static int mode, accepted, closed[2], starts[2], factories;
static uint16_t port;
static bool short_write, blocked, fast, listener_closed;
// Worker startup is acknowledged sequentially. Home 1 owns the first child.
static int homes, overlap_count, child_wake;
static _Thread_local int home;
static pthread_t overlap_home;
static bool handed_off, published, cancelled, paused;
extern int __real_poll(struct pollfd *, nfds_t, int);
extern int64_t __real_plenty_actor_handoff(int64_t, int64_t, int64_t, int64_t);


__attribute__((constructor)) static void init(void) {
    alarm(45);
    guard = open("/dev/null", O_RDONLY | O_CLOEXEC);
    assert(guard >= 0);
    for (int i = 0; i < 2; i++) {
        target[i] = fcntl(guard, F_DUPFD_CLOEXEC, 64);
        assert(target[i] >= 64);
    }
}

int64_t __wrap_plenty_actor_heap(int64_t op, int64_t value) {
    int64_t result = __real_plenty_actor_heap(op, value);
    if (op == 28 && result >= 0) {
        worker = true;
        pthread_mutex_lock(&lock);
        home = homes++;
        pthread_mutex_unlock(&lock);
    }
    if (mode == 2 && worker && home == 1 && op == 23) {
        pthread_mutex_lock(&lock);
        child_wake = (int)result;
        pthread_mutex_unlock(&lock);
    }
    if (mode == 2 && op == 24) {
        pthread_mutex_lock(&lock);
        // Handoff, insertion and enqueue precede this notification under
        // the directory lock. Keep it until the caller has cancelled.
        if (value == child_wake && worker && home == 0 && handed_off && !published) {
            published = true;
            pthread_cond_broadcast(&changed);
            while (!cancelled) pthread_cond_wait(&changed, &lock);
        }
        // The controller signals armed sleepers *after* pausing the epoch.
        if (value == child_wake && !worker) {
            paused = true;
            pthread_cond_broadcast(&changed);
        }
        pthread_mutex_unlock(&lock);
    }
    if (op == 29) worker = false;
    return result;
}

static int connect_peer(bool slow) {
    int fd = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
    assert(fd >= 0);
    if (slow) {
        int bytes = 16384;
        assert(setsockopt(fd, SOL_SOCKET, SO_RCVBUF, &bytes, sizeof(bytes)) == 0);
    }
    struct timeval limit = {.tv_sec = 20};
    assert(setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &limit, sizeof(limit)) == 0);
    struct sockaddr_in addr = {.sin_family = AF_INET, .sin_port = htons(port),
                               .sin_addr.s_addr = htonl(INADDR_LOOPBACK)};
    assert(connect(fd, (struct sockaddr *)&addr, sizeof(addr)) == 0);
    return fd;
}

int64_t __wrap_plenty_actor_handoff(int64_t key, int64_t owner, int64_t wake, int64_t selector) {
    int64_t result = __real_plenty_actor_handoff(key, owner, wake, selector);
    if (mode == 2 && result == 0) {
        pthread_mutex_lock(&lock);
        assert(worker && home == 0 && accepted == 1);
        assert(child_wake == wake);
        handed_off = true;
        pthread_mutex_unlock(&lock);
    }
    return result;
}

int __wrap_poll(struct pollfd *fds, nfds_t count, int timeout) {
    if (mode == 2 && worker && home == 1 && count == 2 && fds[1].fd >= 0) {
        pthread_mutex_lock(&lock);
        // Connect only once this home is already outside the directory,
        // waiting for work. Its ready ticket stays queued across pause.
        // The controller can pause between publishing this sleeper and
        // entering poll. Its eventfd signal remains latched in either order.
        assert(child_wake == fds[0].fd);
        if (!paused && peer < 0) peer = connect_peer(false);
        while (!paused) pthread_cond_wait(&changed, &lock);
        paused = false;
        pthread_mutex_unlock(&lock);
        int result;
        do result = __real_poll(fds, count, timeout); while (result < 0 && errno == EINTR);
        return result;
    }
    return __real_poll(fds, count, timeout);
}

void http_wait_published(void) {
    pthread_mutex_lock(&lock);
    while (!published) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
}

void http_cancelled(void) {
    pthread_mutex_lock(&lock);
    cancelled = true;
    pthread_cond_broadcast(&changed);
    pthread_mutex_unlock(&lock);
}

static ssize_t received(int fd, void *data, size_t count) {
    ssize_t n;
    do n = read(fd, data, count); while (n < 0 && errno == EINTR);
    assert(n >= 0);
    return n;
}

static void request(int fd, const char *path) {
    char text[128];
    int count = snprintf(text, sizeof(text), "GET /%s HTTP/1.1\r\nHost: localhost\r\n\r\n", path);
    assert(count > 0 && (size_t)count < sizeof(text));
    size_t off = 0;
    while (off < (size_t)count) {
        ssize_t n = __real_send(fd, text + off, (size_t)count - off, MSG_NOSIGNAL);
        if (n < 0 && errno == EINTR) continue;
        assert(n > 0);
        off += (size_t)n;
    }
}

static void response(int fd, size_t length, bool slow) {
    char head[2048];
    size_t used = 0;
    do {
        assert(used + 1 < sizeof(head) && received(fd, head + used, 1) == 1);
        head[++used] = '\0';
    } while (used < 4 || memcmp(head + used - 4, "\r\n\r\n", 4) != 0);
    assert(strncmp(head, "HTTP/1.1 200 ", 13) == 0);
    char *field = strcasestr(head, "\r\nContent-Length: ");
    assert(field && strtoul(field + 18, NULL, 10) == length);
    char data[16384];
    for (size_t at = 0; at < length;) {
        size_t remain = length - at;
        ssize_t n = received(fd, data, remain < sizeof(data) ? remain : sizeof(data));
        assert(n > 0);
        for (ssize_t i = 0; i < n; i++)
            assert(data[i] == (slow ? 'Z' : "fast"[at + (size_t)i]));
        at += (size_t)n;
    }
    assert(shutdown(fd, SHUT_WR) == 0);
    assert(received(fd, data, 1) == 0);
    assert(__real_close(fd) == 0);
}

static void *exercise(void *unused) {
    (void)unused;
    if (mode == 3) {
        int first = connect_peer(false);
        request(first, "overlap");
        pthread_mutex_lock(&lock);
        while (overlap_count == 0) pthread_cond_wait(&changed, &lock);
        pthread_mutex_unlock(&lock);
        int second = connect_peer(false);
        request(second, "overlap");
        response(first, 4, false);
        response(second, 4, false);
        return NULL;
    }
    int slow = connect_peer(true);
    request(slow, "slow");
    pthread_mutex_lock(&lock);
    while (!blocked) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
    int quick = connect_peer(false);
    request(quick, "fast");
    response(quick, 4, false);
    pthread_mutex_lock(&lock);
    while (!listener_closed) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
    if (mode == 0) {
        response(slow, 1048576, true);
    } else {
        // Withhold all reads past the drain deadline. The server must
        // close the socket while part of the promised response is pending.
        pthread_mutex_lock(&lock);
        while (!closed[0]) pthread_cond_wait(&changed, &lock);
        pthread_mutex_unlock(&lock);
        char bytes[16384];
        size_t count = 0;
        ssize_t n;
        while ((n = received(slow, bytes, sizeof(bytes))) > 0) count += (size_t)n;
        assert(count > 0 && count < 1048576);
        assert(__real_close(slow) == 0);
    }
    return NULL;
}

void http_clients(uint16_t address, int64_t scenario) {
    port = address;
    mode = (int)scenario;
    accepted = factories = closed[0] = closed[1] = 0;
    starts[0] = starts[1] = 0;
    listener = peer = child_wake = -1;
    homes = overlap_count = 0;
    handed_off = published = cancelled = paused = false;
    short_write = blocked = fast = listener_closed = false;
    if (mode != 2) assert(pthread_create(&clients, NULL, exercise, NULL) == 0);

}

int __wrap_accept4(int fd, struct sockaddr *addr, socklen_t *len, int flags) {
    int socket = __real_accept4(fd, addr, len, flags);
    if (socket < 0) return socket;
    pthread_mutex_lock(&lock);
    assert(worker && accepted < (mode != 2 ? 2 : 1));
    if (accepted == 0) {
        listener = fd;
        parent = pthread_self();
        int bytes = 4096;
        assert(setsockopt(socket, SOL_SOCKET, SO_SNDBUF, &bytes, sizeof(bytes)) == 0);
    } else assert(listener == fd && pthread_equal(parent, pthread_self()));
    int tracked = target[accepted++];
    assert(dup3(socket, tracked, O_CLOEXEC) == tracked);
    assert(__real_close(socket) == 0);
    pthread_mutex_unlock(&lock);
    return tracked;
}

int __wrap_setsockopt(int fd, int level, int option, const void *value, socklen_t size) {
    if (level == IPPROTO_TCP && option == TCP_NODELAY) {
        pthread_mutex_lock(&lock);
        for (int i = 0; i < 2; i++) {
            if (fd != target[i]) continue;
            // HTTP's connection started callback first takes the accepted
            // socket and sets TCP_NODELAY before constructing its factory.
            assert(worker && mode != 2 && starts[i]++ == 0);
        }
        pthread_mutex_unlock(&lock);
    }
    return __real_setsockopt(fd, level, option, value, size);
}

ssize_t __wrap_send(int fd, const void *buf, size_t count, int flags) {
    ssize_t result = __real_send(fd, buf, count, flags);
    int saved = errno;
    if (fd == target[0] && mode != 2) {
        pthread_mutex_lock(&lock);
        assert(worker && !pthread_equal(parent, pthread_self()));
        slow_home = pthread_self();
        if (result > 0 && (size_t)result < count) short_write = true;
        if (short_write && result < 0 && (saved == EAGAIN || saved == EWOULDBLOCK)) {
            blocked = true;
            pthread_cond_broadcast(&changed);
        }
        pthread_mutex_unlock(&lock);
    }
    errno = saved;
    return result;
}

void http_overlap(void) {
    pthread_mutex_lock(&lock);
    assert(worker && mode == 3 && overlap_count < 2);
    if (overlap_count++ == 0) {
        overlap_home = pthread_self();
        pthread_cond_broadcast(&changed);
        while (overlap_count != 2) pthread_cond_wait(&changed, &lock);
    } else {
        assert(!pthread_equal(overlap_home, pthread_self()));
        pthread_cond_broadcast(&changed);
    }
    pthread_mutex_unlock(&lock);
}

void http_fast_handler(void) {
    pthread_mutex_lock(&lock);
    assert(worker && blocked && !fast && !pthread_equal(slow_home, pthread_self()));
    fast = true;
    pthread_mutex_unlock(&lock);
}

void http_created(void) {
    pthread_mutex_lock(&lock);
    assert(worker && mode != 2);
    factories++;
    pthread_mutex_unlock(&lock);
}

int __wrap_close(int fd) {
    pthread_mutex_lock(&lock);
    for (int i = 0; i < 2; i++) {
        if (fd != target[i]) continue;
        assert(worker && accepted > i && closed[i]++ == 0);
        assert((pthread_equal(parent, pthread_self()) != 0) == (i == 1));
        // Closing the socket and occupying its number atomically exposes a
        // duplicate close without a race with unrelated descriptor allocation.
        assert(dup3(guard, fd, O_CLOEXEC) == fd);
        pthread_cond_broadcast(&changed);
        pthread_mutex_unlock(&lock);
        return 0;
    }
    int result = __real_close(fd);
    if (fd >= 0 && fd == listener && !listener_closed) {
        assert(result == 0 && worker && pthread_equal(parent, pthread_self()));
        listener_closed = true;
        pthread_cond_broadcast(&changed);
    }
    pthread_mutex_unlock(&lock);
    return result;
}

void http_verify(void) {
    if (mode != 2) {
        assert(pthread_join(clients, NULL) == 0);
        assert(accepted == 2 && factories == 2);
        if (mode == 3) assert(overlap_count == 2);
        else assert(fast && short_write && blocked);
    } else {
        char byte;
        assert(received(peer, &byte, 1) == 0 && __real_close(peer) == 0);
        assert(published && cancelled && accepted == 1 && factories == 0);
    }
    assert(homes == 2);
    assert(starts[0] == (mode != 2) && starts[1] == (mode != 2));
    assert(listener_closed && closed[0] == 1 && closed[1] == (mode != 2));
}
