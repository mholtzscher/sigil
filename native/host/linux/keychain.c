// Linux Secret Service adapter for the Blood/macOS keychain ABI.
// libsecret replacement for the retired keyring 3.6.3 Rust crate.
// Codes: get = byte count, -1 missing, -3 buffer too small (or the
// stored secret exceeds the 1 MiB Blood ceiling), -2 unavailable;
// set/delete = 0 (delete of a missing entry also 0) or -2. Values
// are kept byte-for-byte; service, account and values must be
// strict UTF-8. Nothing is logged; every other failure (locked
// collections that cannot be unlocked, ambiguous matches, invalid
// stored encodings) collapses to the one sanitized -2. This mirrors
// the previous Rust adapter exactly, including its precedence:
// an invalid-UTF-8 stored secret is -2, not -3.
//
// Matching keyring 3.6.3 (async-secret-service, Dh session) items:
// searched by attributes {service, username, target} with target
// "default" and username = account, across all collections. When
// that finds nothing, keyring falls back to searching the default
// collection by {service, username} only (v1 items without a target
// attribute). Created items carry attributes {service, username,
// target="default", application="rust-keyring"}, label
// "<account>@sigil:default (keyring v3.6.3)", content type
// "text/plain", replace=true, in the default collection, and are
// updated in place when a unique match already exists (including a
// legacy fallback match). Multiple matches are ambiguous (-2).
#include <libsecret/secret.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

static const uint64_t kMaxValueBytes = UINT64_C(1048576); // KEYCHAIN_MAX_VALUE_BYTES
static const char *const kAccounts[] = {
    "github.token",
    "gif.api_key",
    "devtools.ssh_passphrase",
};

static void wipe_bytes(void *p, size_t n) {
    volatile uint8_t *v = (volatile uint8_t *)p;
    for (size_t i = 0; i < n; i++) v[i] = 0;
}

// Mirrors Rust's bytes(): a zero length may carry NULL, a nonzero
// length may not.
static bool bytes_ok(const uint8_t *ptr, uint64_t len) {
    if (len > (uint64_t)SIZE_MAX) return false;
    return len == 0 || ptr != NULL;
}

static bool named(const uint8_t *service, uint64_t service_len,
                  const uint8_t *account, uint64_t account_len,
                  const char **account_out) {
    if (!bytes_ok(service, service_len) || !bytes_ok(account, account_len)) return false;
    if (service_len != 5 || memcmp(service, "sigil", 5) != 0) return false;
    for (size_t i = 0; i < sizeof(kAccounts) / sizeof(kAccounts[0]); i++) {
        size_t n = strlen(kAccounts[i]);
        if (account_len == n && memcmp(account, kAccounts[i], n) == 0) {
            *account_out = kAccounts[i];
            return true;
        }
    }
    return false;
}

// Strict UTF-8, as Rust's str::from_utf8: GLib rejects overlong
// forms, UTF-16 surrogates and values above U+10FFFF. Interior NUL
// bytes are valid data, but g_utf8_validate stops at a NUL, so
// validate each NUL-separated span within the explicit length. A
// zero length may carry NULL; a nonzero length may not.
static bool valid_utf8(const uint8_t *s, size_t len) {
    if (len == 0) return true;
    if (!s) return false;
    size_t start = 0;
    while (start < len) {
        size_t end = start;
        while (end < len && s[end] != 0) end++;
        size_t pos = start;
        while (pos < end) {
            size_t chunk = end - pos;
            if (chunk > (size_t)G_MAXSSIZE) {
                chunk = (size_t)G_MAXSSIZE;
                while (chunk > 0 && (s[pos + chunk] & 0xc0) == 0x80) chunk--;
            }
            if (chunk == 0 ||
                !g_utf8_validate((const gchar *)(s + pos), (gssize)chunk, NULL)) {
                return false;
            }
            pos += chunk;
        }
        start = end + 1;
    }
    return true;
}

typedef enum {
    FIND_FOUND,
    FIND_NOT_FOUND,
    FIND_UNAVAILABLE, // errors and ambiguity both land here
} FindResult;

static GHashTable *search_attrs(const char *account, bool with_target) {
    GHashTable *attrs = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_free);
    if (!attrs) return NULL;
    g_hash_table_insert(attrs, g_strdup("service"), g_strdup("sigil"));
    g_hash_table_insert(attrs, g_strdup("username"), g_strdup(account));
    if (with_target) {
        g_hash_table_insert(attrs, g_strdup("target"), g_strdup("default"));
    }
    return attrs;
}

// Reduces a search result list to the keyring rule: exactly one
// item wins, zero is missing, more than one is ambiguous. On
// FIND_FOUND the caller receives a new reference.
static FindResult take_unique(GList *items, SecretItem **out) {
    if (!items) return FIND_NOT_FOUND;
    if (items->next != NULL) return FIND_UNAVAILABLE;
    *out = (SecretItem *)g_object_ref(items->data);
    return FIND_FOUND;
}


static FindResult finish_search(GList *items, GError *error, SecretItem **out) {
    if (error) {
        g_error_free(error);
        if (items) g_list_free_full(items, g_object_unref);
        return FIND_UNAVAILABLE;
    }
    FindResult r = take_unique(items, out);
    if (items) g_list_free_full(items, g_object_unref);
    return r;
}

static FindResult search_service(SecretService *service, const char *account,
                                 bool with_target, SecretItem **out) {
    GHashTable *attrs = search_attrs(account, with_target);
    if (!attrs) return FIND_UNAVAILABLE;
    GError *error = NULL;
    GList *items = secret_service_search_sync(
        service, NULL, attrs,
        SECRET_SEARCH_ALL | SECRET_SEARCH_UNLOCK | SECRET_SEARCH_LOAD_SECRETS,
        NULL, &error);
    g_hash_table_unref(attrs);
    return finish_search(items, error, out);
}

static SecretCollection *default_collection(SecretService *service) {
    GError *error = NULL;
    SecretCollection *coll = secret_collection_for_alias_sync(
        service, SECRET_COLLECTION_DEFAULT, SECRET_COLLECTION_NONE, NULL, &error);
    if (error) {
        g_error_free(error);
        if (coll) g_object_unref(coll);
        return NULL;
    }
    if (!coll) return NULL;
    if (secret_collection_get_locked(coll)) {
        GList *one = g_list_append(NULL, coll);
        GError *uerr = NULL;
        GList *unlocked = NULL;
        secret_service_unlock_sync(service, one, NULL, &unlocked, &uerr);
        g_list_free(one);
        if (unlocked) g_list_free_full(unlocked, g_object_unref);
        if (uerr) {
            g_error_free(uerr);
            g_object_unref(coll);
            return NULL;
        }
    }
    return coll;
}

// The keyring legacy fallback: the default collection, searched
// without the target attribute. Only reached when the primary
// search found nothing.
static FindResult search_legacy(SecretService *service, const char *account,
                                SecretItem **out) {
    SecretCollection *coll = default_collection(service);
    if (!coll) return FIND_UNAVAILABLE;
    GHashTable *attrs = search_attrs(account, false);
    if (!attrs) {
        g_object_unref(coll);
        return FIND_UNAVAILABLE;
    }
    GError *error = NULL;
    GList *items = secret_collection_search_sync(
        coll, NULL, attrs,
        SECRET_SEARCH_ALL | SECRET_SEARCH_UNLOCK | SECRET_SEARCH_LOAD_SECRETS,
        NULL, &error);
    g_hash_table_unref(attrs);
    g_object_unref(coll);
    return finish_search(items, error, out);
}

static FindResult find_item(SecretService *service, const char *account,
                            SecretItem **out) {
    FindResult r = search_service(service, account, true, out);
    if (r != FIND_NOT_FOUND) return r;
    return search_legacy(service, account, out);
}

static SecretService *connect_service(void) {
    GError *error = NULL;
    SecretService *service = secret_service_get_sync(
        SECRET_SERVICE_OPEN_SESSION | SECRET_SERVICE_LOAD_COLLECTIONS, NULL, &error);
    if (error) {
        g_error_free(error);
        if (service) g_object_unref(service);
        return NULL;
    }
    return service;
}

// secret_value_new copies the bytes; wipe our copy before release.
static SecretValue *value_from(const uint8_t *value, uint64_t len) {
    const char *text = len > 0 ? (const char *)value : "";
    return secret_value_new(text, (gssize)len, "text/plain");
}

static void release_value(SecretValue *value) {
    if (!value) return;
    gsize n = 0;
    const gchar *bytes = secret_value_get(value, &n);
    if (bytes && n > 0) wipe_bytes((void *)bytes, n);
    secret_value_unref(value);
}

int64_t sigil_keychain_get(const uint8_t *service, uint64_t service_len,
                           const uint8_t *account, uint64_t account_len,
                           uint8_t *out, uint64_t cap) {
    const char *acct = NULL;
    if (!named(service, service_len, account, account_len, &acct)) return -2;
    if (cap > 0 && !out) return -2;

    SecretService *svc = connect_service();
    if (!svc) return -2;
    SecretItem *item = NULL;
    FindResult found = find_item(svc, acct, &item);
    g_object_unref(svc);
    if (found == FIND_NOT_FOUND) return -1;
    if (found != FIND_FOUND) return -2;

    // The keyring adapter decodes the stored secret as UTF-8 first,
    // so a bad encoding is unavailable (-2) even when the caller's
    // buffer is also too small for it.
    GError *error = NULL;
    int64_t rc = -2;
    SecretValue *value = NULL;
    if (secret_item_load_secret_sync(item, NULL, &error)) {
        value = secret_item_get_secret(item);
        if (value) {
            gsize len = 0;
            const gchar *bytes = secret_value_get(value, &len);
            if ((len == 0 || bytes != NULL) && valid_utf8((const uint8_t *)bytes, len)) {
                if ((uint64_t)len > kMaxValueBytes || (uint64_t)len > cap) {
                    rc = -3;
                } else {
                    if (len > 0) memcpy(out, bytes, len);
                    rc = (int64_t)len;
                }
            }
        }
    }
    if (error) g_error_free(error);
    g_object_unref(item);
    return rc;
}

int64_t sigil_keychain_set(const uint8_t *service, uint64_t service_len,
                           const uint8_t *account, uint64_t account_len,
                           const uint8_t *value, uint64_t value_len) {
    const char *acct = NULL;
    if (!named(service, service_len, account, account_len, &acct)) return -2;
    if (!bytes_ok(value, value_len)) return -2;
    if (value_len > kMaxValueBytes) return -2;
    if (!valid_utf8(value, (size_t)value_len)) return -2;

    SecretService *svc = connect_service();
    if (!svc) return -2;
    SecretItem *item = NULL;
    FindResult found = find_item(svc, acct, &item);
    int64_t rc = -2;
    SecretValue *secret = value_from(value, value_len);
    if (found == FIND_FOUND) {
        GError *error = NULL;
        if (secret && secret_item_set_secret_sync(item, secret, NULL, &error)) rc = 0;
        if (error) g_error_free(error);
        g_object_unref(item);
    } else if (found == FIND_NOT_FOUND) {
        SecretCollection *coll = default_collection(svc);
        if (coll && secret) {
            GHashTable *attrs = search_attrs(acct, true);
            if (attrs) {
                g_hash_table_insert(attrs, g_strdup("application"), g_strdup("rust-keyring"));
                char label[512];
                snprintf(label, sizeof(label), "%s@sigil:default (keyring v3.6.3)", acct);
                GError *error = NULL;
                SecretItem *created = secret_item_create_sync(
                    coll, NULL, attrs, label, secret,
                    SECRET_ITEM_CREATE_REPLACE, NULL, &error);
                if (created) {
                    g_object_unref(created);
                    if (!error) rc = 0;
                }
                if (error) g_error_free(error);
                g_hash_table_unref(attrs);
            }
        }
        if (coll) g_object_unref(coll);
    }
    release_value(secret);
    g_object_unref(svc);
    return rc;
}

int64_t sigil_keychain_delete(const uint8_t *service, uint64_t service_len,
                              const uint8_t *account, uint64_t account_len) {
    const char *acct = NULL;
    if (!named(service, service_len, account, account_len, &acct)) return -2;

    SecretService *svc = connect_service();
    if (!svc) return -2;
    SecretItem *item = NULL;
    FindResult found = find_item(svc, acct, &item);
    g_object_unref(svc);
    if (found == FIND_NOT_FOUND) return 0;
    if (found != FIND_FOUND) return -2;
    GError *error = NULL;
    bool ok = secret_item_delete_sync(item, NULL, &error);
    if (error) g_error_free(error);
    g_object_unref(item);
    return ok ? 0 : -2;
}
