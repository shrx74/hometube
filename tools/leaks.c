// Loaded into HomeTube and every program it starts, for tools/leaks.py. No name outside this
// computer is ever really looked up: each leads to a made-up address, and connections to that
// one go to the tool's own "internet". Every such look-up is written down, because it tells the
// network what is watched even when the connection itself then takes the proxy.
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <netdb.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

#define OUTSIDE "127.66.0.1"
extern char *program_invocation_short_name;

static void note(const char *what, const char *name) {
    const char *file = getenv("LEAKS_LOG");
    char line[600];
    if (!file) return;
    int n = snprintf(line, sizeof line, "%s %s %s\n", program_invocation_short_name, what, name);
    int f = open(file, O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC, 0600);
    if (f < 0) return;
    if (write(f, line, n) < 0) perror("leaks");
    close(f);
}

static int is_address(const char *name) {
    struct in6_addr to;
    return inet_pton(AF_INET, name, &to) == 1 || inet_pton(AF_INET6, name, &to) == 1;
}

int getaddrinfo(const char *name, const char *port, const struct addrinfo *hints, struct addrinfo **out) {
    static int (*real)(const char *, const char *, const struct addrinfo *, struct addrinfo **);
    if (!real) real = dlsym(RTLD_NEXT, "getaddrinfo");
    // With AI_NUMERICHOST a program only asks whether this is an address already.
    if (name && *name && strcmp(name, "localhost") && !is_address(name) && !(hints && hints->ai_flags & AI_NUMERICHOST)) {
        note("LOOKUP", name);
        return real(OUTSIDE, port, hints, out);
    }
    return real(name, port, hints, out);
}

int connect(int fd, const struct sockaddr *to, socklen_t len) {
    static int (*real)(int, const struct sockaddr *, socklen_t);
    if (!real) real = dlsym(RTLD_NEXT, "connect");
    if (to && to->sa_family == AF_INET) {
        struct sockaddr_in at = *(const struct sockaddr_in *)to;
        char ip[40];
        inet_ntop(AF_INET, &at.sin_addr, ip, sizeof ip);
        if (!strcmp(ip, OUTSIDE)) {
            const char *port = getenv(ntohs(at.sin_port) == 443 ? "LEAKS_TLS" : "LEAKS_PORT");
            at.sin_port = htons(port ? atoi(port) : 9);
            inet_pton(AF_INET, "127.0.0.1", &at.sin_addr);
            return real(fd, (struct sockaddr *)&at, sizeof at);
        }
        if (strncmp(ip, "127.", 4) && strcmp(ip, "0.0.0.0")) note("CONNECT", ip);
    }
    if (to && to->sa_family == AF_INET6) {
        const struct in6_addr *at = &((const struct sockaddr_in6 *)to)->sin6_addr;
        char ip[60];
        if (!IN6_IS_ADDR_LOOPBACK(at)) note("CONNECT", inet_ntop(AF_INET6, at, ip, sizeof ip));
    }
    return real(fd, to, len);
}
