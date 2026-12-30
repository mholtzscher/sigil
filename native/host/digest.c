// SHA-256 and strict Ed25519 verification for the Blood host, via
// libsodium (pinned by native/scripts/prepare-sodium.sh). This
// replaces the retired Rust digest crate; the C ABI is unchanged:
// sigil_sha256_fd, sigil_sha256_bytes, sigil_verify_ed25519.
//
// The descriptor in sigil_sha256_fd belongs to the caller: bytes
// are read from offset 0 with pread, so neither the caller's read
// offset nor an already-buffered header changes what is hashed,
// and the path is never reopened. A regular file whose size is
// not exactly expected_len, or that changes size while hashing,
// is refused. On every failure the output buffer is untouched.
// No signing and no keys live here: the caller supplies the
// public-key bytes per call.

#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sodium.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#define SIGIL_DIGEST_LEN 32u
#define SIGIL_ED25519_KEY_LEN 32u
#define SIGIL_ED25519_SIG_LEN 64u
#define SIGIL_CHUNK 8192u

// libsodium must be initialised before the crypto entry points
// used below. pthread_once makes the first call from any worker
// thread safe; sodium_init itself is idempotent afterwards.
static pthread_once_t sigil_sodium_once = PTHREAD_ONCE_INIT;
static int sigil_sodium_ready = 0;

static void sigil_sodium_init_once(void) {
    sigil_sodium_ready = sodium_init() >= 0;
}

static bool sigil_sodium_ok(void) {
    if (pthread_once(&sigil_sodium_once, sigil_sodium_init_once) != 0) {
        return false;
    }
    return sigil_sodium_ready;
}

// Length of a regular file behind fd, or -1 for an invalid
// descriptor, a non-regular file, or a negative size.
static int64_t sigil_regular_len(int fd) {
    struct stat st;
    if (fstat(fd, &st) != 0) {
        return -1;
    }
    if (!S_ISREG(st.st_mode) || st.st_size < 0) {
        return -1;
    }
    return (int64_t)st.st_size;
}

// Length claims crossing this ABI must fit the signed range the
// Rust original enforced (isize::MAX); keep that bound so an
// oversize claim is refused before any pointer is dereferenced.
static bool sigil_len_fits(uint64_t len) {
    return len <= (uint64_t)INT64_MAX;
}

int64_t sigil_sha256_fd(int32_t fd, uint64_t expected_len, uint8_t *out,
                        uint64_t cap) {
    if (fd < 0 || cap < SIGIL_DIGEST_LEN || out == NULL) {
        return -1;
    }
    if (!sigil_sodium_ok()) {
        return -1;
    }
    if (expected_len > (uint64_t)INT64_MAX ||
        sigil_regular_len(fd) != (int64_t)expected_len) {
        return -1;
    }
    crypto_hash_sha256_state state;
    if (crypto_hash_sha256_init(&state) != 0) {
        return -1;
    }
    uint8_t buf[SIGIL_CHUNK];
    uint64_t offset = 0;
    while (offset < expected_len) {
        uint64_t remaining = expected_len - offset;
        size_t want = remaining < SIGIL_CHUNK ? (size_t)remaining : SIGIL_CHUNK;
        ssize_t n;
        do {
            n = pread(fd, buf, want, (off_t)offset);
        } while (n < 0 && errno == EINTR);
        if (n <= 0) {
            return -1; // read failure, or the file shrank under us
        }
        if (crypto_hash_sha256_update(&state, buf, (size_t)n) != 0) {
            return -1;
        }
        offset += (uint64_t)n;
    }
    if (sigil_regular_len(fd) != (int64_t)expected_len) {
        return -1; // grew or shrank while hashing
    }
    uint8_t digest[SIGIL_DIGEST_LEN];
    if (crypto_hash_sha256_final(&state, digest) != 0) {
        return -1;
    }
    memcpy(out, digest, SIGIL_DIGEST_LEN);
    return (int64_t)SIGIL_DIGEST_LEN;
}

int64_t sigil_sha256_bytes(const uint8_t *input, uint64_t len, uint8_t *out,
                           uint64_t cap) {
    if (cap < SIGIL_DIGEST_LEN || out == NULL) {
        return -1;
    }
    if (!sigil_len_fits(len) || !sigil_len_fits(cap)) {
        return -1;
    }
    if (len > 0 && input == NULL) {
        return -1;
    }
    if (!sigil_sodium_ok()) {
        return -1;
    }
    uint8_t digest[SIGIL_DIGEST_LEN];
    if (crypto_hash_sha256(digest, len == 0 ? (const uint8_t *)"" : input,
                           (size_t)len) != 0) {
        return -1;
    }
    memcpy(out, digest, SIGIL_DIGEST_LEN);
    return (int64_t)SIGIL_DIGEST_LEN;
}

bool sigil_verify_ed25519(const uint8_t *key, uint64_t key_len,
                          const uint8_t *message, uint64_t message_len,
                          const uint8_t *signature, uint64_t signature_len) {
    if (key_len != SIGIL_ED25519_KEY_LEN ||
        signature_len != SIGIL_ED25519_SIG_LEN) {
        return false;
    }
    if (!sigil_len_fits(message_len)) {
        return false;
    }
    if (key == NULL || signature == NULL ||
        (message_len > 0 && message == NULL)) {
        return false;
    }
    if (!sigil_sodium_ok()) {
        return false;
    }
    // libsodium's detached verification is the strict check: it
    // rejects small-order/non-canonical encodings and S values
    // outside the group order, matching the verify_strict
    // contract of the retired Rust binding.
    return crypto_sign_verify_detached(
               signature,
               message_len == 0 ? (const uint8_t *)"" : message,
               (unsigned long long)message_len, key) == 0;
}