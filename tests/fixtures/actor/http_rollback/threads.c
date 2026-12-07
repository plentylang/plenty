#include <assert.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <pthread.h>
#include <stdint.h>
#include <unistd.h>

enum { slots = 16, groups = 3 };
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed = PTHREAD_COND_INITIALIZER;
static int started[groups], holding[groups], released[groups], ended[groups];
static _Thread_local int armed = -1;

void rollback_check(bool ok, const char *label, int64_t size) {
    if (!ok) {
        fprintf(stderr, "rollback: %.*s\n", (int)size, label);
        abort();
    }
}

void rollback_begin(void) {
    alarm(40);
    for (int i = 0; i < groups; ++i)
        started[i] = holding[i] = released[i] = ended[i] = 0;
}

void rollback_arm(int64_t group) {
    pthread_mutex_lock(&lock);
    while (!started[group]) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
    armed = group;
}

void rollback_fill(int64_t group) {
    pthread_mutex_lock(&lock);
    started[group] = 1;
    pthread_cond_broadcast(&changed);
    while (holding[group] < slots) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
}

void rollback_release(int64_t group) {
    pthread_mutex_lock(&lock);
    released[group] = 1;
    pthread_cond_broadcast(&changed);
    while (ended[group] < slots) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
}

void rollback_finished(int64_t group) {
    pthread_mutex_lock(&lock);
    ++ended[group];
    pthread_cond_broadcast(&changed);
    pthread_mutex_unlock(&lock);
}

extern int64_t __real_plenty_actor_heap(int64_t, int64_t);
int64_t __wrap_plenty_actor_heap(int64_t op, int64_t value) {
    int64_t result = __real_plenty_actor_heap(op, value);
    // RESTORE has finished unwinding the attempted copy. Its reservation
    // remains live until the sender validates and unreserves under the lock.
    if (op == 17 && armed >= 0) {
        int group = armed;
        armed = -1;
        pthread_mutex_lock(&lock);
        ++holding[group];
        pthread_cond_broadcast(&changed);
        while (!released[group]) pthread_cond_wait(&changed, &lock);
        pthread_mutex_unlock(&lock);
    }
    return result;
}
