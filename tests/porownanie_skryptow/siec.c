/* Dzieci próby mają dostęp wyłącznie do lokalnych atrap, także dla nazw DNS. */
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <dlfcn.h>
#include <errno.h>
#include <netdb.h>
#include <string.h>
#include <sys/socket.h>

int connect(int fd, const struct sockaddr *addr, socklen_t len) {
    if (addr->sa_family != AF_INET || len < sizeof(struct sockaddr_in) ||
        ((const struct sockaddr_in *)addr)->sin_addr.s_addr != htonl(INADDR_LOOPBACK)) {
        errno = ENETUNREACH;
        return -1;
    }
    int (*real_connect)(int, const struct sockaddr *, socklen_t) = dlsym(RTLD_NEXT, "connect");
    return real_connect(fd, addr, len);
}

int getaddrinfo(const char *name, const char *service, const struct addrinfo *hints, struct addrinfo **out) {
    if (name && strcmp(name, "127.0.0.1") && strcmp(name, "localhost")) return EAI_NONAME;
    int (*resolve)(const char *, const char *, const struct addrinfo *, struct addrinfo **) = dlsym(RTLD_NEXT, "getaddrinfo");
    return resolve(name ? "127.0.0.1" : NULL, service, hints, out);
}
