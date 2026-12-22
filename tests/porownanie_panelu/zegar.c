// Próba linuksowa: ta sama data dla HTTP i aplikacji, zegar upływu czasu działa normalnie.
#define _GNU_SOURCE
#include <time.h>
#include <fcntl.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <unistd.h>

static const time_t teraz = 1795856400;

// Także mtime odebranego pliku pochodzi z zegara próby, nie z zegara jądra.
int rename(const char *src, const char *dst) {
    if (strstr(dst, "/jarvo/inbox/")) {
        const struct timespec czas[2] = {{.tv_sec = teraz}, {.tv_sec = teraz}};
        if (utimensat(AT_FDCWD, src, czas, AT_SYMLINK_NOFOLLOW)) return -1;
    }
    return syscall(SYS_renameat, AT_FDCWD, src, AT_FDCWD, dst);
}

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
