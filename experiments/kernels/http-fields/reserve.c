// Callgrind-only workaround for its mapping size limit on x86-64 Linux.
// Try adjacent hints and return only a complete 64 GiB reservation.
#define _GNU_SOURCE
#include <sys/mman.h>
#include <sys/syscall.h>
#include <unistd.h>
#include <stdint.h>
#include <errno.h>

void *mmap(void *address, size_t length, int prot, int flags, int fd, off_t offset) {
    if (address || length != (1ULL << 36) || prot != PROT_NONE ||
        flags != (MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE) || fd != -1 || offset)
        return (void *)syscall(SYS_mmap, address, length, prot, flags, fd, offset);
    const size_t chunk = 1ULL << 30;
    for (uintptr_t base = 1ULL << 36; base <= (1ULL << 39); base += length) {
        size_t used = 0;
        for (; used < length; used += chunk) {
            void *want = (void *)(base + used);
            void *got = (void *)syscall(SYS_mmap, want, chunk, prot, flags, fd, offset);
            if (got != want) {
                if (got != MAP_FAILED) syscall(SYS_munmap, got, chunk);
                break;
            }
        }
        if (used == length) return (void *)base;
        while (used) {
            used -= chunk;
            syscall(SYS_munmap, (void *)(base + used), chunk);
        }
    }
    errno = ENOMEM;
    return MAP_FAILED;
}
