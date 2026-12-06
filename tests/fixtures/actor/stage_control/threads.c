// Admit only the four fresh test threads to the private actor worker scope.
// The real scoped-thread trampoline retains its normal storage and return ABI.
#define _GNU_SOURCE
#include <assert.h>
#include <pthread.h>
#include <stdint.h>
#include <unistd.h>

extern int64_t plenty_actor_worker_scope(int64_t (*entry)(int64_t), int64_t);
typedef void *(*thread_entry)(void *);
extern int __real_pthread_create(pthread_t *, const pthread_attr_t *,
                                 thread_entry, void *);
static struct launch { thread_entry entry; void *input; } launches[4];
static unsigned launched;
static pthread_barrier_t overlap;

__attribute__((constructor)) static void setup(void) {
    alarm(20);
    assert(pthread_barrier_init(&overlap, NULL, 2) == 0);
}

static int64_t call_thread(int64_t value) {
    struct launch *job = (void *)(intptr_t)value;
    return (intptr_t)job->entry(job->input);
}

static void *guarded(void *input) {
    return (void *)(intptr_t)plenty_actor_worker_scope(call_thread, (intptr_t)input);
}

int __wrap_pthread_create(pthread_t *thread, const pthread_attr_t *attr,
                          thread_entry entry, void *input) {
    assert(launched < 4);
    struct launch *job = &launches[launched++];
    *job = (struct launch){entry, input};
    return __real_pthread_create(thread, attr, guarded, job);
}

void control_overlap(void) {
    int result = pthread_barrier_wait(&overlap);
    assert(result == 0 || result == PTHREAD_BARRIER_SERIAL_THREAD);
}
