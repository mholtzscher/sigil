// Thin Linux bindings for probe.blood: /proc enumeration, raw file
// reads (stat/status/cmdline/statm contents returned unparsed for
// Blood's procfs parsers), the exe symlink, and the single-pid
// start lookup used by live_check (ownership checked there before
// any start value is revealed). No filtering or row assembly here.
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#include <unistd.h>
#include <fcntl.h>
#include <dirent.h>
#include <limits.h>

static int cmp_int(const void *a, const void *b) {
    int x = *(const int *)a;
    int y = *(const int *)b;
    return (x > y) - (x < y);
}

static int *list_pids(size_t *count_out) {
    DIR *dir = opendir("/proc");
    if (dir == NULL) {
        return NULL;
    }
    size_t cap = 1024;
    size_t count = 0;
    int *pids = (int *)malloc(cap * sizeof(int));
    if (pids == NULL) {
        closedir(dir);
        return NULL;
    }
    struct dirent *entry;
    while ((entry = readdir(dir)) != NULL) {
        const char *name = entry->d_name;
        if (name[0] < '1' || name[0] > '9') {
            continue;
        }
        char *end = NULL;
        long pid = strtol(name, &end, 10);
        if (end == name || *end != '\0' || pid <= 0 || pid > 4294967295L) {
            continue;
        }
        if (count == cap) {
            cap *= 2;
            int *grown = (int *)realloc(pids, cap * sizeof(int));
            if (grown == NULL) {
                free(pids);
                closedir(dir);
                return NULL;
            }
            pids = grown;
        }
        pids[count++] = (int)pid;
    }
    closedir(dir);
    qsort(pids, count, sizeof(int), cmp_int);
    *count_out = count;
    return pids;
}

static int64_t read_path(const char *path, unsigned char *out, uint64_t cap) {
    if (out == NULL || cap == 0) {
        return -1;
    }
    int fd = open(path, O_RDONLY);
    if (fd < 0) {
        return -1;
    }
    uint64_t total = 0;
    while (total < cap) {
        ssize_t n = read(fd, out + total, (size_t)(cap - total));
        if (n < 0) {
            close(fd);
            return -1;
        }
        if (n == 0) {
            break;
        }
        total += (uint64_t)n;
    }
    close(fd);
    return (int64_t)total;
}

static void proc_path(char *dst, size_t cap, uint32_t pid, const char *file) {
    snprintf(dst, cap, "/proc/%u/%s", pid, file);
}

int64_t sigil_process_platform(void) { return 1; }
int64_t sigil_process_own_pid(void) { return (int64_t)getpid(); }
int64_t sigil_process_own_uid(void) { return (int64_t)getuid(); }

int64_t sigil_process_pids(unsigned char *out, uint64_t cap) {
    if (out == NULL || cap < 4) {
        return -1;
    }
    size_t count = 0;
    int *pids = list_pids(&count);
    if (pids == NULL || count > (size_t)(cap / 4)) {
        free(pids);
        return -1;
    }
    for (size_t i = 0; i < count; i++) {
        uint32_t value = (uint32_t)pids[i];
        out[i * 4] = (unsigned char)(value & 0xffu);
        out[i * 4 + 1] = (unsigned char)((value >> 8) & 0xffu);
        out[i * 4 + 2] = (unsigned char)((value >> 16) & 0xffu);
        out[i * 4 + 3] = (unsigned char)((value >> 24) & 0xffu);
    }
    free(pids);
    return (int64_t)(count * 4);
}

int64_t sigil_process_page_size(void) {
    long ps = sysconf(_SC_PAGESIZE);
    return ps > 0 ? (int64_t)ps : 4096;
}

int64_t sigil_process_start(uint32_t pid) {
    if (pid == 0) {
        return -3;
    }
    char path[64];
    unsigned char buf[4096];
    proc_path(path, sizeof(path), pid, "stat");
    int64_t n = read_path(path, buf, sizeof(buf) - 1);
    if (n < 0) {
        return -3;
    }
    buf[n] = '\0';
    char *close_paren = strrchr((const char *)buf, ')');
    if (close_paren == NULL || close_paren[1] == '\0') {
        return -1;
    }
    char *save = NULL;
    char *tok = strtok_r(close_paren + 2, " \n", &save);
    if (tok == NULL) {
        return -1;
    }
    if (tok[0] == 'Z' || tok[0] == 'X' || tok[0] == 'x') {
        return -3;
    }
    char *start_tok = NULL;
    for (int field = 3; field <= 22; field++) {
        if (field > 3) {
            tok = strtok_r(NULL, " \n", &save);
            if (tok == NULL) {
                return -1;
            }
        }
        if (field == 22) {
            start_tok = tok;
        }
    }
    if (start_tok == NULL) {
        return -1;
    }
    char *end = NULL;
    unsigned long long start = strtoull(start_tok, &end, 10);
    if (end == start_tok || *end != '\0') {
        return -1;
    }
    unsigned char sbuf[16384];
    proc_path(path, sizeof(path), pid, "status");
    int64_t sn = read_path(path, sbuf, sizeof(sbuf) - 1);
    if (sn < 0) {
        return -3;
    }
    sbuf[sn] = '\0';
    const char *p = (const char *)sbuf;
    const char *uid_line = NULL;
    while ((p = strstr(p, "Uid:")) != NULL) {
        if (p == (const char *)sbuf || p[-1] == '\n') {
            uid_line = p;
            break;
        }
        p += 4;
    }
    if (uid_line == NULL) {
        return -1;
    }
    unsigned long uid = strtoul(uid_line + 4, NULL, 10);
    if ((uid_t)uid != getuid()) {
        return -2;
    }
    return (int64_t)start;
}

int64_t sigil_process_uid_of(uint32_t pid) {
    (void)pid;
    return -1;
}

int64_t sigil_process_alive(uint32_t pid) {
    (void)pid;
    return -1;
}

int64_t sigil_process_memory(uint32_t pid) {
    (void)pid;
    return -1;
}

int64_t sigil_process_name(uint32_t pid, unsigned char *out, uint64_t cap) {
    (void)pid;
    (void)out;
    (void)cap;
    return -1;
}

int64_t sigil_process_exe(uint32_t pid, unsigned char *out, uint64_t cap) {
    if (out == NULL || cap == 0) {
        return -1;
    }
    char path[64];
    proc_path(path, sizeof(path), pid, "exe");
    char linkbuf[4096];
    ssize_t n = readlink(path, linkbuf, sizeof(linkbuf) - 1);
    if (n < 0) {
        return -1;
    }
    linkbuf[n] = '\0';
    size_t len = (size_t)n;
    size_t room = (size_t)cap;
    size_t give = len < room ? len : room;
    memcpy(out, linkbuf, give);
    return (int64_t)give;
}

int64_t sigil_process_cmd(uint32_t pid, unsigned char *out, uint64_t cap) {
    (void)pid;
    (void)out;
    (void)cap;
    return -1;
}

int64_t sigil_process_ports(uint32_t pid, unsigned char *out, uint64_t cap) {
    (void)pid;
    (void)out;
    (void)cap;
    return -1;
}

int64_t sigil_process_raw(uint32_t pid, uint64_t kind, unsigned char *out, uint64_t cap) {
    const char *file;
    switch (kind) {
        case 0: file = "stat"; break;
        case 1: file = "status"; break;
        case 2: file = "cmdline"; break;
        case 3: file = "statm"; break;
        default: return -1;
    }
    char path[64];
    proc_path(path, sizeof(path), pid, file);
    return read_path(path, out, cap);
}