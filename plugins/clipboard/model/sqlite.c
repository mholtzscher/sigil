#include <sqlite3.h>
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <limits.h>

/* Minimal bridges where the plain sqlite3 ABI cannot be used directly
   from Blood FFI: open flags, prepare tail, SQLITE_TRANSIENT, and copying
   column bytes into a caller-owned buffer. Handles cross the FFI as
   exact u64 (uintptr_t); all SQL and policy live in sqlite.blood. */

uint64_t sigil_sqlite_open(const char* path, size_t len, int* err) {
    if (!err) return 0;
    *err = 9100;
    if (!path || len == 0 || len > (size_t)INT_MAX) return 0;
    /* len includes the trailing NUL appended by the caller; require it
       before the pointer reaches any C API that expects a C string. */
    if (path[len - 1] != '\0') return 0;
    if (len > 1 && memchr(path, '\0', len - 1) != NULL) return 0;
    sqlite3* db = NULL;
    /* READWRITE without CREATE: never creates. NOFOLLOW: final component
       must not be a symlink. No URI, no VFS override. */
    int rc = sqlite3_open_v2(path, &db,
                             SQLITE_OPEN_READWRITE | SQLITE_OPEN_NOFOLLOW,
                             NULL);
    *err = rc;
    if (rc != SQLITE_OK) {
        if (db) sqlite3_close_v2(db);
        return 0;
    }
    return (uint64_t)(uintptr_t)db;
}

int sigil_sqlite_prepare(uint64_t db, const char* sql, size_t n,
                         uint64_t* stmt) {
    if (!stmt) return 9100;
    *stmt = 0;
    if (!db || !sql || n > (size_t)INT_MAX) return 9100;
    if (n > 0 && memchr(sql, '\0', n) != NULL) return 9100;
    const char* tail = NULL;
    sqlite3_stmt* st = NULL;
    int rc = sqlite3_prepare_v2((sqlite3*)(uintptr_t)db, sql, (int)n, &st,
                                &tail);
    if (rc != SQLITE_OK) {
        if (st) sqlite3_finalize(st);
        *stmt = 0;
        return rc;
    }
    /* prepare-one: anything but separators after the first statement is
       refused and the statement is finalized, not leaked. */
    if (tail && tail < sql + n) {
        const char* end = sql + n;
        while (tail < end && (*tail == ' ' || *tail == '\t' ||
                              *tail == '\n' || *tail == '\r' ||
                              *tail == ';'))
            tail++;
        if (tail < end) {
            sqlite3_finalize(st);
            *stmt = 0;
            return 9001;
        }
    }
    if (!st) return 9002;
    *stmt = (uint64_t)(uintptr_t)st;
    return SQLITE_OK;
}

int sigil_sqlite_bind_text(uint64_t stmt, int idx, const char* p, size_t n) {
    if (!stmt || idx < 1 || idx > 32766 || n > (size_t)INT_MAX) return 9100;
    if (n == 0) {
        static const char empty[] = "";
        return sqlite3_bind_text((sqlite3_stmt*)(uintptr_t)stmt, idx, empty,
                                 0, SQLITE_TRANSIENT);
    }
    if (!p) return 9100;
    return sqlite3_bind_text((sqlite3_stmt*)(uintptr_t)stmt, idx, p, (int)n,
                             SQLITE_TRANSIENT);
}

int sigil_sqlite_col_copy(uint64_t stmt, int col, char* buf, size_t cap) {
    if (!stmt || col < 0 || col >= 2000) return 9100;
    sqlite3_stmt* st = (sqlite3_stmt*)(uintptr_t)stmt;
    int t = sqlite3_column_type(st, col);
    if (t == SQLITE_NULL) return 0;
    if (t != SQLITE_TEXT && t != SQLITE_BLOB) return -9101;
    const void* p = sqlite3_column_blob(st, col);
    int n = sqlite3_column_bytes(st, col);
    if (n < 0 || (n > 0 && !p)) return -9102;
    if (buf && cap >= (size_t)n && n > 0) memcpy(buf, p, (size_t)n);
    return n;
}