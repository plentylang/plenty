// Route this test's single hostname to a private DNS server. The native
// helper still calls libc getaddrinfo and writes its ordinary socketpair.
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <assert.h>
#include <dirent.h>
#include <errno.h>
#include <netdb.h>
#include <nss.h>
#include <pthread.h>
#include <resolv.h>
#include <semaphore.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

extern int __real_getaddrinfo(const char *, const char *, const struct addrinfo *, struct addrinfo **);
extern int __real_socketpair(int, int, int, int[2]);

static pthread_key_t helper_marker;
static sem_t helper_exit;
static pthread_t home;
static struct sockaddr_in server, client;
enum { READER = 1, WRITER = 2 };
static int server_fd, writer_fd;
static struct stat sockets[2];
static _Thread_local bool capture_pair;
static uint8_t packet[512];
static size_t query_len;
static bool observed, replied, returned;

// The production detached helper returns only after releasing its job,
// result buffer, write end and lookup slot.
static void helper_finished(void *marker) {
    (void)marker;
    assert(sem_post(&helper_exit) == 0);
}

__attribute__((constructor)) static void setup(void) {
    alarm(30);
    assert(pthread_key_create(&helper_marker, helper_finished) == 0);
    assert(sem_init(&helper_exit, 0, 0) == 0);
    // Test-process-only NSS selection. Skip host files, caches such as
    // nss-resolve, and search domains configured on the machine.
    assert(__nss_configure_lookup("hosts", "dns") == 0);
    server_fd = socket(AF_INET, SOCK_DGRAM | SOCK_CLOEXEC, 0);
    assert(server_fd >= 0);
    server.sin_family = AF_INET;
    server.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    assert(bind(server_fd, (struct sockaddr *)&server, sizeof(server)) == 0);
    socklen_t len = sizeof(server);
    assert(getsockname(server_fd, (struct sockaddr *)&server, &len) == 0);
}

void pinned_dns_start(void) {
    home = pthread_self();
    capture_pair = true;
    writer_fd = -1;
    query_len = 0;
    observed = replied = returned = false;
}

void pinned_dns_returned(void) {
    assert(pthread_equal(home, pthread_self()) && !returned);
    returned = true;
}

int __wrap_socketpair(int domain, int type, int protocol, int pair[2]) {
    int result = __real_socketpair(domain, type, protocol, pair);
    if (capture_pair && result == 0 && domain == AF_UNIX && (type & SOCK_STREAM)) {
        capture_pair = false;
        writer_fd = pair[1];
        for (int i = 0; i < 2; ++i) {
            assert(fstat(pair[i], &sockets[i]) == 0 && S_ISSOCK(sockets[i].st_mode));
        }
        assert(sockets[0].st_ino != sockets[1].st_ino);
    }
    return result;
}

int __wrap_getaddrinfo(const char *name, const char *service, const struct addrinfo *hints,
                       struct addrinfo **result) {
    if (!name || strcmp(name, "pinned.plenty.test.") != 0)
        return __real_getaddrinfo(name, service, hints, result);
    assert(!pthread_equal(home, pthread_self()));
    assert(pthread_setspecific(helper_marker, &helper_exit) == 0);
    assert(res_init() == 0);
    res_nclose(&_res);
    _res.nscount = 1;
    _res.nsaddr_list[0] = server;
    _res.options = RES_INIT | RES_RECURSE;
    _res.retrans = 15;
    _res.retry = 1;
    // One IPv4 query keeps the wire assertion independent of A/AAAA ordering.
    struct addrinfo ipv4 = *hints;
    ipv4.ai_family = AF_INET;
    return __real_getaddrinfo(name, service, &ipv4, result);
}

// Linux can reuse a closed descriptor number while the stage and libc helper
// continue running. Match the original socket objects across all open fds so
// a recycled number is harmless and a leaked duplicate is still detected.
static unsigned open_endpoints(void) {
    assert(writer_fd >= 0);
    DIR *fds = opendir("/proc/self/fd");
    assert(fds);
    unsigned found = 0;
    for (;;) {
        errno = 0;
        struct dirent *entry = readdir(fds);
        if (!entry) {
            assert(errno == 0);
            break;
        }
        if (entry->d_name[0] == '.') continue;
        struct stat st;
        if (fstatat(dirfd(fds), entry->d_name, &st, 0) < 0) {
            assert(errno == ENOENT);  // An unrelated fd closed during the scan.
            continue;
        }
        for (int i = 0; i < 2; ++i) {
            if (st.st_dev == sockets[i].st_dev && st.st_ino == sockets[i].st_ino)
                found |= 1U << i;
        }
    }
    assert(closedir(fds) == 0);
    return found;
}

void pinned_dns_hold(void) {
    socklen_t len = sizeof(client);
    ssize_t n;
    do { n = recvfrom(server_fd, packet, sizeof(packet), 0, (struct sockaddr *)&client, &len); }
    while (n < 0 && errno == EINTR);
    static const char question[] = "\006pinned\006plenty\004test\000\000\001\000\001";
    assert(n == (ssize_t)(12 + sizeof(question) - 1));
    assert(memcmp(packet + 12, question, sizeof(question) - 1) == 0);
    query_len = (size_t)n;
    assert(open_endpoints() == (READER | WRITER));
}

void pinned_dns_observe(void) {
    assert(pthread_equal(home, pthread_self()));
    assert(query_len && !observed && !replied);
    observed = true;
}

void pinned_dns_reply(void) {
    assert(observed && !replied);
    // Echo the ID and question. Supply one A record for 192.0.2.42.
    packet[2] = 0x81;
    packet[3] = 0x80;
    packet[7] = 1;
    const uint8_t answer[] = {0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 0, 0, 4, 192, 0, 2, 42};
    memcpy(packet + query_len, answer, sizeof(answer));
    size_t size = query_len + sizeof(answer);
    ssize_t sent;
    do { sent = sendto(server_fd, packet, size, 0, (struct sockaddr *)&client, sizeof(client)); }
    while (sent < 0 && errno == EINTR);
    assert(sent == (ssize_t)size);
    replied = true;
}

void pinned_dns_abandon(void) {
    // The resolver is still waiting for a UDP reply. Its output socket
    // sees EOF as soon as shutdown releases the actor's suspended read.
    assert(open_endpoints() == WRITER);
    char byte;
    assert(recv(writer_fd, &byte, 1, MSG_PEEK | MSG_DONTWAIT) == 0);
    pinned_dns_reply();
}

void pinned_dns_verify(bool abandon) {
    int result;
    do { result = sem_wait(&helper_exit); } while (result < 0 && errno == EINTR);
    assert(result == 0 && observed && replied && returned == !abandon);
    assert(open_endpoints() == 0);
}
