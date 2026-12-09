#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed = PTHREAD_COND_INITIALIZER;
static bool parked;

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

void http_direct_check(bool ok, const char *label, int64_t size) {
    if (!ok) {
        fprintf(stderr, "direct completion: %.*s\n", (int)size, label);
        abort();
    }
}
