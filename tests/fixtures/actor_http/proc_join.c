// Linux control: count tasks immediately after joining the only worker.
// The number of delayed observations depends on scheduling and may be zero.
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

static int thread_count(void) {
    FILE *status = fopen("/proc/self/status", "r");
    if (status == NULL) {
        perror("status");
        exit(1);
    }
    int count = -1;
    char line[256];
    while (fgets(line, sizeof(line), status)) {
        if (sscanf(line, "Threads: %d", &count) == 1) break;
    }
    fclose(status);
    if (count < 1) {
        fputs("missing Threads field\n", stderr);
        exit(1);
    }
    return count;
}

static long long monotonic_us(void) {
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now) != 0) {
        perror("clock_gettime");
        exit(1);
    }
    return (long long)now.tv_sec * 1000000 + now.tv_nsec / 1000;
}

static void *finish(void *arg) {
    return arg;
}

int main(void) {
    const int trials = 5000;
    int delayed = 0;
    long long longest_us = 0;
    for (int i = 0; i < trials; i++) {
        pthread_t worker;
        if (pthread_create(&worker, NULL, finish, NULL) || pthread_join(worker, NULL)) {
            fputs("worker creation or join failed\n", stderr);
            return 1;
        }
        long long start = monotonic_us();
        if (thread_count() == 1) continue;
        delayed++;
        while (thread_count() != 1) {
            if (monotonic_us() - start > 1000000) {
                fputs("joined task persisted for more than one second\n", stderr);
                return 1;
            }
        }
        long long elapsed = monotonic_us() - start;
        if (elapsed > longest_us) longest_us = elapsed;
    }
    printf("successful joins %d, delayed observations %d, longest %lld us\n",
           trials, delayed, longest_us);
}
