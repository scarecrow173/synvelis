#define _GNU_SOURCE
#include <execinfo.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/syscall.h>
#include <sys/types.h>
#include <unistd.h>

extern void *__libc_malloc(size_t size);
extern void *__libc_calloc(size_t nmemb, size_t size);
extern void *__libc_realloc(void *ptr, size_t size);
extern void __libc_free(void *ptr);
extern void *__libc_memalign(size_t alignment, size_t size);

static int trace_fd = -1;
static volatile int trace_lock = 0;
static __thread int in_trace = 0;

__attribute__((constructor)) static void trace_constructor(void) {
    const char *path = getenv("ALLOC_TRACE_PATH");
    if (path != NULL && path[0] != '\0') {
        trace_fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0666);
    }
}

static void write_all(const char *buf, size_t len) {
    while (len > 0) {
        ssize_t written = write(trace_fd, buf, len);
        if (written <= 0) {
            return;
        }
        buf += written;
        len -= (size_t)written;
    }
}

static void lock_trace(void) {
    while (__sync_lock_test_and_set(&trace_lock, 1) != 0) {
    }
}

static void unlock_trace(void) {
    __sync_lock_release(&trace_lock);
}

static void trace_allocation(char kind, size_t size, size_t align) {
    if (trace_fd < 0 || in_trace) {
        return;
    }
    in_trace = 1;
    lock_trace();

    void *frames[24];
    int nframes = backtrace(frames, 24);
    char **symbols = backtrace_symbols(frames, nframes);
    long tid = syscall(SYS_gettid);
    char header[256];
    int len = snprintf(header, sizeof(header),
                       "alloc kind=%c size=%zu align=%zu tid=%ld frames=%d\n",
                       kind, size, align, tid, nframes);
    if (len > 0) {
        write_all(header, (size_t)len < sizeof(header) ? (size_t)len : sizeof(header) - 1);
    }
    if (symbols != NULL) {
        for (int i = 0; i < nframes; ++i) {
            write_all("  ", 2);
            write_all(symbols[i], strlen(symbols[i]));
            write_all("\n", 1);
        }
        __libc_free(symbols);
    } else {
        for (int i = 0; i < nframes; ++i) {
            char frame[64];
            int flen = snprintf(frame, sizeof(frame), "  %p\n", frames[i]);
            if (flen > 0) {
                write_all(frame, (size_t)flen);
            }
        }
    }
    write_all("--\n", 3);

    unlock_trace();
    in_trace = 0;
}

void *malloc(size_t size) {
    void *ptr = __libc_malloc(size);
    trace_allocation('m', size, 0);
    return ptr;
}

void *calloc(size_t nmemb, size_t size) {
    void *ptr = __libc_calloc(nmemb, size);
    trace_allocation('c', nmemb * size, 0);
    return ptr;
}

void *realloc(void *ptr, size_t size) {
    void *out = __libc_realloc(ptr, size);
    trace_allocation('r', size, 0);
    return out;
}

int posix_memalign(void **memptr, size_t alignment, size_t size) {
    void *ptr = __libc_memalign(alignment, size);
    if (ptr == NULL) {
        return 12;
    }
    *memptr = ptr;
    trace_allocation('p', size, alignment);
    return 0;
}

void *aligned_alloc(size_t alignment, size_t size) {
    void *ptr = __libc_memalign(alignment, size);
    trace_allocation('a', size, alignment);
    return ptr;
}

void *memalign(size_t alignment, size_t size) {
    void *ptr = __libc_memalign(alignment, size);
    trace_allocation('a', size, alignment);
    return ptr;
}
