// Thin macOS process facts via libproc/sysctl for probe.blood.
// Blood owns filtering, assembly and live_check mapping; this file
// only answers one scalar/text fact per call and checks ownership
// (pbi_uid vs getuid) before exe/argv reads. ports() lists one
// owned pid's TCP listeners via proc_pidinfo(PROC_PIDLISTFDS) +
// proc_pidfdinfo(PROC_PIDFDSOCKETINFO); any failure yields no
// ports. Linux ports are filled by Blood from procfs in the shell.
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#include <unistd.h>
#include <sys/types.h>
#include <sys/sysctl.h>
#include <libproc.h>
#include <arpa/inet.h>
#include <limits.h>

static int64_t copy_out(const char *text, unsigned char *out, uint64_t cap) {
    if (text == NULL || out == NULL || cap == 0) {
        return -1;
    }
    size_t len = strlen(text);
    size_t room = (size_t)cap;
    size_t n = len < room ? len : room;
    memcpy(out, text, n);
    return (int64_t)n;
}

static int own_bsdinfo(uint32_t pid, struct proc_bsdinfo *info) {
    if (proc_pidinfo((int)pid, PROC_PIDTBSDINFO, 0, info, sizeof(*info)) != (int)sizeof(*info)) {
        return 0;
    }
    return 1;
}

#if defined(__BYTE_ORDER__) && __BYTE_ORDER__ != __ORDER_LITTLE_ENDIAN__
#error "sigil_process_pids requires a little-endian host"
#endif
_Static_assert(sizeof(pid_t) == 4, "pid snapshot requires 4-byte pid_t");

int64_t sigil_process_pids(unsigned char *out, uint64_t cap) {
    if (out == NULL || cap < sizeof(pid_t) || cap > (uint64_t)INT_MAX) {
        return -1;
    }
    int buffersize = (int)(cap - cap % sizeof(pid_t));
    int bytes = proc_listpids(PROC_ALL_PIDS, 0, out, buffersize);
    if (bytes < 0 || bytes % (int)sizeof(pid_t) != 0 || bytes == buffersize) {
        return -1;
    }
    return bytes;
}

int64_t sigil_process_own_pid(void) { return (int64_t)getpid(); }
int64_t sigil_process_own_uid(void) { return (int64_t)getuid(); }

int64_t sigil_process_page_size(void) {
    long ps = sysconf(_SC_PAGESIZE);
    return ps > 0 ? (int64_t)ps : 4096;
}

int64_t sigil_process_uid_of(uint32_t pid) {
    struct proc_bsdinfo info;
    if (!own_bsdinfo(pid, &info)) {
        return -1;
    }
    return (int64_t)info.pbi_uid;
}

int64_t sigil_process_alive(uint32_t pid) {
    struct proc_bsdinfo info;
    if (!own_bsdinfo(pid, &info)) {
        return 0;
    }
    return info.pbi_status == SZOMB ? 0 : 1;
}

int64_t sigil_process_start(uint32_t pid) {
    if (pid == 0) {
        return -3;
    }
    struct proc_bsdinfo info;
    if (!own_bsdinfo(pid, &info)) {
        return -3;
    }
    if (info.pbi_status == SZOMB) {
        return -3;
    }
    if (info.pbi_uid != getuid()) {
        return -2;
    }
    uint64_t secs = (uint64_t)info.pbi_start_tvsec;
    uint64_t usecs = (uint64_t)info.pbi_start_tvusec;
    if (usecs >= 1000000ULL || secs > ((uint64_t)INT64_MAX - usecs) / 1000000ULL) {
        return -1;
    }
    return (int64_t)(secs * 1000000ULL + usecs);
}

int64_t sigil_process_memory(uint32_t pid) {
    struct proc_bsdinfo info;
    if (!own_bsdinfo(pid, &info) || info.pbi_uid != getuid()) {
        return -1;
    }
    struct proc_taskinfo task;
    if (proc_pidinfo((int)pid, PROC_PIDTASKINFO, 0, &task, sizeof(task)) != (int)sizeof(task)) {
        return -1;
    }
    return (int64_t)task.pti_resident_size;
}

int64_t sigil_process_name(uint32_t pid, unsigned char *out, uint64_t cap) {
    struct proc_bsdinfo info;
    if (!own_bsdinfo(pid, &info) || info.pbi_uid != getuid()) {
        return -1;
    }
    return copy_out(info.pbi_comm, out, cap);
}

int64_t sigil_process_exe(uint32_t pid, unsigned char *out, uint64_t cap) {
    struct proc_bsdinfo info;
    if (!own_bsdinfo(pid, &info) || info.pbi_uid != getuid()) {
        return -1;
    }
    if (out == NULL || cap == 0 || cap > 1048576) {
        return -1;
    }
    char path[4096];
    int len = proc_pidpath((int)pid, path, (uint32_t)sizeof(path));
    if (len <= 0) {
        return -1;
    }
    path[sizeof(path) - 1] = '\0';
    return copy_out(path, out, cap);
}

int64_t sigil_process_cmd(uint32_t pid, unsigned char *out, uint64_t cap) {
    struct proc_bsdinfo info;
    if (!own_bsdinfo(pid, &info)) {
        return -1;
    }
    if (info.pbi_uid != getuid()) {
        return -2;
    }
    if (out == NULL || cap == 0) {
        return -1;
    }
    int mib[3] = { CTL_KERN, KERN_PROCARGS2, (int)pid };
    size_t size = 0;
    if (sysctl(mib, 3, NULL, &size, NULL, 0) != 0 || size < sizeof(int)) {
        return -1;
    }
    char *buf = (char *)malloc(size);
    if (buf == NULL) {
        return -1;
    }
    if (sysctl(mib, 3, buf, &size, NULL, 0) != 0 || size < sizeof(int)) {
        free(buf);
        return -1;
    }
    int argc = 0;
    memcpy(&argc, buf, sizeof(int));
    if (argc <= 0) {
        free(buf);
        return 0;
    }
    const char *p = buf + sizeof(int);
    const char *end = buf + size;
    const char *nul = (const char *)memchr(p, '\0', (size_t)(end - p));
    if (nul == NULL) {
        free(buf);
        return -1;
    }
    const char *args = nul + 1;
    while (args < end && *args == '\0') {
        args++;
    }
    const char *args_end = args;
    for (int i = 0; i < argc; i++) {
        if (args_end >= end) {
            free(buf);
            return -1;
        }
        const char *term = (const char *)memchr(args_end, '\0', (size_t)(end - args_end));
        if (term == NULL) {
            free(buf);
            return -1;
        }
        args_end = term + 1;
    }
    uint64_t text_len = (uint64_t)(args_end - args - 1);
    uint64_t take = text_len < cap ? text_len : cap;
    for (uint64_t i = 0; i < take; i++) {
        unsigned char c = (unsigned char)args[i];
        out[i] = c == 0 ? (unsigned char)' ' : c;
    }
    free(buf);
    return (int64_t)take;
}

static int64_t append_text(const char *text, unsigned char *out, uint64_t cap, int64_t written) {
    for (size_t i = 0; text[i] != '\0' && written < (int64_t)cap; i++) {
        out[written++] = (unsigned char)text[i];
    }
    return written;
}

int64_t sigil_process_ports(uint32_t pid, unsigned char *out, uint64_t cap) {
    if (out == NULL || cap == 0 || pid == 0) {
        return 0;
    }
    struct proc_bsdinfo info;
    if (!own_bsdinfo(pid, &info) || info.pbi_uid != getuid() || info.pbi_status == SZOMB) {
        return 0;
    }
    size_t fd_cap = 256;
    struct proc_fdinfo *fds = NULL;
    int bytes = -1;
    for (;;) {
        fds = (struct proc_fdinfo *)malloc(fd_cap * sizeof(struct proc_fdinfo));
        if (fds == NULL) {
            return 0;
        }
        bytes = proc_pidinfo((int)pid, PROC_PIDLISTFDS, 0, fds, (int)(fd_cap * sizeof(struct proc_fdinfo)));
        if (bytes < 0) {
            free(fds);
            return 0;
        }
        if ((size_t)bytes < fd_cap * sizeof(struct proc_fdinfo)) {
            break;
        }
        free(fds);
        fds = NULL;
        if (fd_cap >= 65536) {
            return 0;
        }
        fd_cap *= 2;
    }
    if (bytes % (int)sizeof(struct proc_fdinfo) != 0) {
        free(fds);
        return 0;
    }
    size_t count = (size_t)bytes / sizeof(struct proc_fdinfo);
    int64_t written = 0;
    for (size_t i = 0; i < count; i++) {
        if (fds[i].proc_fdtype != PROX_FDTYPE_SOCKET || fds[i].proc_fd < 0) {
            continue;
        }
        struct socket_fdinfo sock;
        int got = proc_pidfdinfo((int)pid, fds[i].proc_fd, PROC_PIDFDSOCKETINFO, &sock, sizeof(sock));
        if (got != (int)sizeof(sock)) {
            continue;
        }
        if (sock.psi.soi_kind != SOCKINFO_TCP) {
            continue;
        }
        if (sock.psi.soi_proto.pri_tcp.tcpsi_state != TSI_S_LISTEN) {
            continue;
        }
        uint16_t port = ntohs((uint16_t)sock.psi.soi_proto.pri_tcp.tcpsi_ini.insi_lport);
        if (port == 0) {
            continue;
        }
        char text[16];
        snprintf(text, sizeof(text), "%s%u", written > 0 ? " " : "", (unsigned)port);
        written = append_text(text, out, cap, written);
        if (written >= (int64_t)cap) {
            break;
        }
    }
    free(fds);
    return written;
}

int64_t sigil_process_raw(uint32_t pid, uint64_t kind, unsigned char *out, uint64_t cap) {
    (void)pid;
    (void)kind;
    (void)out;
    (void)cap;
    return -1;
}