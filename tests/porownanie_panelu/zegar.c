// Próba linuksowa: ta sama data dla HTTP i aplikacji, zegar upływu czasu działa normalnie.
#define _GNU_SOURCE
#include <time.h>
#include <sys/syscall.h>
#include <unistd.h>

static const time_t teraz = 1795856400;

time_t time(time_t *p) {
    if (p) *p = teraz;
    return teraz;
}

int clock_gettime(clockid_t id, struct timespec *ts) {
    if (id != CLOCK_REALTIME && id != CLOCK_REALTIME_COARSE)
        return syscall(SYS_clock_gettime, id, ts);
    *ts = (struct timespec){ .tv_sec = teraz };
    return 0;
}
