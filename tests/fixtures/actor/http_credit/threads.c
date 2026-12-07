#include <assert.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed = PTHREAD_COND_INITIALIZER;
static struct schedule {
    pthread_t home[3];
    uint64_t address[3];
    int admissions, parent_fills, handled[4], offers[3], credits;
    bool started[3], parent_full, refused, retry, child_full, retained;
    bool peer_response, peer_credit, waiting_turn;
} s;

void http_credit_check(bool ok, const char *label, int64_t size) {
    if (!ok) {
        fprintf(stderr, "credit contention: %.*s\n", (int)size, label);
        abort();
    }
}

void http_credit_begin(void) {
    alarm(40);
    s = (struct schedule){0};
}

int64_t http_credit_admitted(uint64_t id) {
    pthread_mutex_lock(&lock);
    assert(s.started[0] && pthread_equal(s.home[0], pthread_self()));
    assert(s.admissions < 2);
    int role = ++s.admissions;
    s.address[role] = id;
    pthread_mutex_unlock(&lock);
    return role;
}

void http_credit_started(int64_t role) {
    pthread_mutex_lock(&lock);
    assert(role >= 0 && role < 3 && !s.started[role]);
    s.started[role] = true;
    s.home[role] = pthread_self();
    if (role != 0) assert((pthread_equal(s.home[0], pthread_self()) != 0) == (role == 2));
    pthread_cond_broadcast(&changed);
    pthread_mutex_unlock(&lock);
}

void http_credit_wait_first(void) {
    pthread_mutex_lock(&lock);
    while (!s.started[1]) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
}

void http_credit_hold_parent(void) {
    pthread_mutex_lock(&lock);
    assert(s.started[2] && !s.parent_full);
    s.parent_full = true;
    pthread_cond_broadcast(&changed);
    while (!s.retry) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
}

void http_credit_wait_parent(void) {
    pthread_mutex_lock(&lock);
    while (!s.parent_full) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
}

void http_credit_outbound_refused(void) {
    pthread_mutex_lock(&lock);
    assert(s.parent_full && s.parent_fills == 0 && !s.refused);
    s.refused = true;
    pthread_mutex_unlock(&lock);
}

void http_credit_before_retry(void) {
    pthread_mutex_lock(&lock);
    assert(s.refused && s.parent_fills == 0 && !s.retry);
    s.retry = true;
    pthread_cond_broadcast(&changed);
    while (s.parent_fills < 16) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
}

void http_credit_parent_dequeued(void) {
    pthread_mutex_lock(&lock);
    assert(s.retry && ++s.parent_fills <= 16);
    if (s.parent_fills == 16) pthread_cond_broadcast(&changed);
    pthread_mutex_unlock(&lock);
}

void http_credit_before_credit(uint64_t id) {
    pthread_mutex_lock(&lock);
    int role = id == s.address[1] ? 1 : 2;
    assert(id == s.address[role] && ++s.offers[role] <= (role == 1 ? 2 : 1));
    if (role == 1 && !s.credits)
        while (!s.child_full) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
}

void http_credit_hold_child(void) {
    pthread_mutex_lock(&lock);
    assert(s.parent_fills == 16 && !s.child_full);
    s.child_full = true;
    pthread_cond_broadcast(&changed);
    while (!s.peer_response || !s.peer_credit) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
}

void http_credit_retained(uint64_t id) {
    pthread_mutex_lock(&lock);
    if (id == s.address[1] && !s.retained) {
        assert(s.child_full && !s.credits);
        s.retained = true;
        pthread_cond_broadcast(&changed);
    }
    pthread_mutex_unlock(&lock);
}

void http_credit_wait_retained(void) {
    pthread_mutex_lock(&lock);
    while (!s.retained) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
}

void http_credit_handled(int64_t request) {
    pthread_mutex_lock(&lock);
    assert(request >= 1 && request <= 3 && ++s.handled[request] == 1);
    if (request == 1) assert(s.parent_full && !s.refused);
    if (request == 2) assert(s.retained && s.credits == 0);
    if (request == 3) assert(s.credits == 1);
    assert(pthread_equal(s.home[request == 2 ? 2 : 1], pthread_self()));
    pthread_mutex_unlock(&lock);
}

void http_credit_peer_response(void) {
    pthread_mutex_lock(&lock);
    assert(s.handled[2] && !s.credits);
    s.peer_response = true;
    pthread_cond_broadcast(&changed);
    pthread_mutex_unlock(&lock);
}

void http_credit_peer_credited(void) {
    pthread_mutex_lock(&lock);
    assert(s.handled[2] && !s.credits && !s.peer_credit);
    s.peer_credit = true;
    pthread_cond_broadcast(&changed);
    pthread_mutex_unlock(&lock);
}

void http_credit_waiting_turn(void) {
    pthread_mutex_lock(&lock);
    assert(s.peer_credit && s.peer_response && !s.credits);
    s.waiting_turn = true;
    pthread_mutex_unlock(&lock);
}

void http_credit_credit_received(void) {
    pthread_mutex_lock(&lock);
    assert(s.waiting_turn && !s.handled[3] && ++s.credits == 1);
    pthread_mutex_unlock(&lock);
}

void http_credit_final_credit(void) {
    pthread_mutex_lock(&lock);
    assert(s.offers[1] == 2 && s.handled[3] && ++s.credits == 2);
    pthread_mutex_unlock(&lock);
}

void http_credit_verify(void) {
    assert(s.offers[1] == 2 && s.offers[2] == 1 && s.peer_credit);
    assert(s.credits == 2 && s.handled[1] && s.handled[2] && s.handled[3]);
    alarm(0);
}
