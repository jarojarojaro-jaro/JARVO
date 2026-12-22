/* Wspólna próbka losowości dla uuid4 w porównaniu: każdy odczyt getrandom(32) daje kolejny blok z pliku.
   Tylko dla procesu Rusta (zmienna PROBA_WIDEO_LOSOWANIE); Python dostaje tę samą próbkę w preambule. */
#define _GNU_SOURCE
#include <fcntl.h>
#include <stdlib.h>
#include <sys/syscall.h>
#include <unistd.h>

ssize_t getrandom(void *buf, size_t len, unsigned int flags) {
    if (len == 32 && flags == 0) {
        const char *sciezka = getenv("PROBA_WIDEO_LOSOWANIE");
        if (sciezka && *sciezka) {
            static int fd = -1;
            static off_t pozycja = 0;
            if (fd < 0) fd = open(sciezka, O_RDONLY);
            if (fd >= 0) {
                ssize_t n = pread(fd, buf, 32, pozycja);
                if (n == 32) {
                    pozycja += 32;
                    return 32;
                }
            }
        }
    }
    return syscall(SYS_getrandom, buf, len, flags);
}
