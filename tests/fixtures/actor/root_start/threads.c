// The two peers occupy different homes. Every first turn runs on a
// scheduler thread, including those acknowledged before a normal run.
#include <assert.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <unistd.h>

static pthread_t controller, first_peer;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static unsigned peers;
static _Atomic uint16_t port;

__attribute__((constructor)) static void setup(void) {
    controller = pthread_self();
    alarm(20);
}

void root_start_observe(bool peer) {
    assert(!pthread_equal(controller, pthread_self()));
    if (peer) {
        assert(pthread_mutex_lock(&lock) == 0);
        if (peers++ == 0) first_peer = pthread_self();
        else assert(!pthread_equal(first_peer, pthread_self()));
        assert(pthread_mutex_unlock(&lock) == 0);
    }
}
void root_start_publish_port(uint16_t value) { atomic_store(&port, value); }
uint16_t root_start_port(void) { return atomic_load(&port); }
