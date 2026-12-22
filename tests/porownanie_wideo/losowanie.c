/* Wspólna próbka losowości dla uuid4 w porównaniu: wywołania syscall(SYS_getrandom, buf, 32, 0)
   (tak getrandom 0.2 w Ruście woła libc::syscall) dostają kolejne 32-bajtowe bloki z pliku.
   Tylko dla procesu Rusta (zmienna PROBA_WIDEO_LOSOWANIE); Python dostaje tę samą próbkę w preambule. */
#define _GNU_SOURCE
#include <stdarg.h>
#include <stdlib.h>
#include <string.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

static long prawdziwy(long n, long a1, long a2, long a3, long a4, long a5, long a6) {
#if defined(__x86_64__)
    long ret;
    register long r10 __asm__("r10") = a4;
    register long r8 __asm__("r8") = a5;
    register long r9 __asm__("r9") = a6;
    __asm__ volatile("syscall"
                     : "=a"(ret)
                     : "a"(n), "D"(a1), "S"(a2), "d"(a3), "r"(r10), "r"(r8), "r"(r9)
                     : "rcx", "r11", "memory");
    return ret;
#elif defined(__aarch64__)
    register long x8 __asm__("x8") = n;
    register long x0 __asm__("x0") = a1;
    register long x1 __asm__("x1") = a2;
    register long x2 __asm__("x2") = a3;
    register long x3 __asm__("x3") = a4;
    register long x4 __asm__("x4") = a5;
    register long x5 __asm__("x5") = a6;
    __asm__ volatile("svc 0"
                     : "+r"(x0)
                     : "r"(x8), "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5)
                     : "memory");
    return x0;
#else
    (void)n, (void)a1, (void)a2, (void)a3, (void)a4, (void)a5, (void)a6;
    return -1;
#endif
}

/* Zegar: ścienny stały jak w zegar.so, monotoniczny stały tylko w próbie (PROBA_WIDEO_ZEGAR_MONO),
   żeby `czas_s` z time.monotonic() w ciecie.py był porównywalny. */
int clock_gettime(clockid_t id, struct timespec *ts) {
    if (id == CLOCK_REALTIME || id == CLOCK_REALTIME_COARSE) {
        *ts = (struct timespec){.tv_sec = 1797854400, .tv_nsec = 0};
        return 0;
    }
    if ((id == CLOCK_MONOTONIC || id == CLOCK_MONOTONIC_RAW || id == CLOCK_MONOTONIC_COARSE)
        && getenv("PROBA_WIDEO_ZEGAR_MONO")) {
        *ts = (struct timespec){.tv_sec = 0, .tv_nsec = 0};
        return 0;
    }
    return (int)prawdziwy(SYS_clock_gettime, id, (long)ts, 0, 0, 0, 0);
}

long syscall(long number, ...) {
    va_list ap;
    va_start(ap, number);
    long a1 = va_arg(ap, long);
    long a2 = va_arg(ap, long);
    long a3 = va_arg(ap, long);
    long a4 = va_arg(ap, long);
    long a5 = va_arg(ap, long);
    long a6 = va_arg(ap, long);
    va_end(ap);
    if (number == SYS_getrandom && (a2 == 32 || a2 == 4) && a3 == 0) {
        const char *sciezka = getenv("PROBA_WIDEO_LOSOWANIE");
        if (sciezka && *sciezka) {
            static int fd = -1;
            static off_t pozycja = 0;
            if (fd < 0) fd = (int)prawdziwy(SYS_openat, -100 /* AT_FDCWD */, (long)sciezka, 0 /* O_RDONLY */, 0, 0, 0);
            if (fd >= 0) {
                if (a2 == 32) {
                    long n = prawdziwy(SYS_pread64, fd, a1, 32, pozycja, 0, 0);
                    if (n == 32) {
                        pozycja += 32;
                        return 32;
                    }
                } else {
                    char tmp[32];
                    long n = prawdziwy(SYS_pread64, fd, (long)tmp, 32, pozycja, 0, 0);
                    if (n == 32) {
                        pozycja += 32;
                        memcpy((void *)a1, tmp, (size_t)a2);
                        return a2;
                    }
                }
            }
        }
    }
    return prawdziwy(number, a1, a2, a3, a4, a5, a6);
}
