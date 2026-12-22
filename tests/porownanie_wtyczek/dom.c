/* Tylko dla procesu próby na Linuksie. pwd i biblioteka standardowa Rusta
   mają widzieć ten sam sztuczny dom co HOME. Nie sięgamy do baz kont hosta. */
#define _GNU_SOURCE
#include <errno.h>
#include <pwd.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

int getpwuid_r(uid_t uid, struct passwd *pw, char *buf, size_t len, struct passwd **out) {
    const char *home = getenv("HOME");
    *out = NULL;
    if (uid != getuid() || !home || !*home) return 0;
    size_t n = strlen(home) + 1;
    if (n > len) return ERANGE;
    *pw = (struct passwd){.pw_name = "proba", .pw_passwd = "x", .pw_uid = uid,
                          .pw_gid = getgid(), .pw_gecos = "", .pw_shell = "/bin/sh",
                          .pw_dir = memcpy(buf, home, n)};
    *out = pw;
    return 0;
}

struct passwd *getpwuid(uid_t uid) {
    static _Thread_local struct passwd user;
    static _Thread_local char buf[8192];
    struct passwd *out;
    int err = getpwuid_r(uid, &user, buf, sizeof(buf), &out);
    if (err) errno = err;
    return out;
}
