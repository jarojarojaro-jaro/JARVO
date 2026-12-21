/* Linux: stały czas ścienny obu programów, bez zatrzymywania timeoutów. */
#define _GNU_SOURCE
#include <sys/time.h>
#include <sys/syscall.h>
#include <unistd.h>
#include <time.h>

static const time_t chwila = 1797854400;

/* Znacznik zatrzymanego serwisu zapisuje PID. W próbie nigdy nie jest to żywy proces. */
pid_t getpid(void) {
    return 42000000;
}

time_t time(time_t *t) {
    if (t) *t = chwila;
    return chwila;
}

int gettimeofday(struct timeval *tv, void *tz) {
    if (tz && syscall(SYS_gettimeofday, NULL, tz)) return -1;
    *tv = (struct timeval){.tv_sec = chwila};
    return 0;
}

int clock_gettime(clockid_t id, struct timespec *ts) {
    if (id != CLOCK_REALTIME && id != CLOCK_REALTIME_COARSE)
        return syscall(SYS_clock_gettime, id, ts);
    *ts = (struct timespec){.tv_sec = chwila};
    return 0;
}
