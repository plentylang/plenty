#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed = PTHREAD_COND_INITIALIZER;
static bool parked;
static int64_t port = -1;

void http_direct_park(void) {
    pthread_mutex_lock(&lock);
    parked = true;
    pthread_cond_broadcast(&changed);
    pthread_mutex_unlock(&lock);
}

void http_direct_wait_parked(void) {
    alarm(30);
    pthread_mutex_lock(&lock);
    while (!parked) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
}

void http_direct_publish_port(int64_t value) {
    pthread_mutex_lock(&lock);
    port = value;
    pthread_cond_broadcast(&changed);
    pthread_mutex_unlock(&lock);
}

int64_t http_direct_wait_port(void) {
    alarm(30);
    pthread_mutex_lock(&lock);
    while (port < 0) pthread_cond_wait(&changed, &lock);
    int64_t value = port;
    pthread_mutex_unlock(&lock);
    return value;
}

void http_direct_check(bool ok, const char *label, int64_t size) {
    if (!ok) {
        fprintf(stderr, "direct completion: %.*s\n", (int)size, label);
        abort();
    }
}
