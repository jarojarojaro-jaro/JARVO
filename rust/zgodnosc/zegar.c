/* Linux: stały czas ścienny obu programów, bez zatrzymywania timeoutów. */
#define _GNU_SOURCE
#include <stdatomic.h>
#include <stdlib.h>
#include <sys/random.h>
#include <sys/sysinfo.h>
#include <sys/time.h>
#include <sys/syscall.h>
#include <unistd.h>
#include <time.h>

static const time_t chwila = 1797854400;

/* CPython czyta getloadavg, a rdzeń bezpośrednio sysinfo. Oba dostają pomiar sprzed startu pary. */
int sysinfo(struct sysinfo *info) {
    int wynik = syscall(SYS_sysinfo, info);
    const char *dane = getenv("PROBA_JARVO_OBCIAZENIE");
    if (wynik == 0 && dane) {
        for (int i = 0; i < 3; i++) {
            char *koniec;
            info->loads[i] = strtoul(dane, &koniec, 10);
            dane = koniec;
        }
    }
    return wynik;
}

int getloadavg(double *wartosci, int ile) {
    struct sysinfo info;
    if (sysinfo(&info) != 0) return -1;
    if (ile > 3) ile = 3;
    for (int i = 0; i < ile; i++) wartosci[i] = (double)info.loads[i] / (1UL << SI_LOAD_SHIFT);
    return ile;
}

/* Tylko dla dwóch procesów próby profilu lekkiego, każdy dostaje jeden odczyt próbki z memfd.
   Inne odczyty (w tym losowanie środowiska interpretera) należą do systemu. */
ssize_t getrandom(void *buf, size_t len, unsigned int flags) {
    static atomic_flag uzyto = ATOMIC_FLAG_INIT;
    if (len == 32 && flags == 0 && !atomic_flag_test_and_set(&uzyto)) {
        const char *fd = getenv("PROBA_JARVO_LOSOWANIE_FD");
        if (fd) {
            char *koniec;
            long plik = strtol(fd, &koniec, 10);
            if (*fd && !*koniec && plik >= 3 && pread(plik, buf, len, 0) == (ssize_t)len)
                return len;
        }
    }
    return syscall(SYS_getrandom, buf, len, flags);
}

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
