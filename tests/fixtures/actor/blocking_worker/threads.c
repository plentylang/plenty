#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>

struct launch {
    void (*entry)(uintptr_t, uintptr_t);
    uintptr_t worker;
};

static void *run(void *arg) {
    struct launch *job = arg;
    job->entry(42, job->worker);
    return NULL;
}

void blocking_test_launch(uint64_t entry, uint64_t worker) {
    struct launch job = {(void (*)(uintptr_t, uintptr_t))(uintptr_t)entry, worker};
    pthread_t thread;
    if (pthread_create(&thread, NULL, run, &job) || pthread_join(thread, NULL))
        abort();
}
