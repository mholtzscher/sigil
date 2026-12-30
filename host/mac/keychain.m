// macOS Security-framework generic-password adapter (service
// "sigil"). Status codes to Blood: get returns the byte count on
// success, -1 not found, -3 larger buffer needed, -2 unavailable;
// set/delete return 0 or -2. Other OSStatuses are sanitized to
// unavailable here; nothing is logged.
#import <Foundation/Foundation.h>
#import <Security/Security.h>
#include <stdint.h>
#include <string.h>

static NSString *sigil_keychain_str(const uint8_t *bytes, uint64_t len) {
    return [[NSString alloc] initWithBytes:bytes
                                  length:(NSUInteger)len
                                encoding:NSUTF8StringEncoding];
}

static NSDictionary *sigil_keychain_query(NSString *service, NSString *account) {
    return @{
        (__bridge id)kSecClass : (__bridge id)kSecClassGenericPassword,
        (__bridge id)kSecAttrService : service,
        (__bridge id)kSecAttrAccount : account,
    };
}

int64_t sigil_keychain_get(const uint8_t *service, uint64_t service_len,
                           const uint8_t *account, uint64_t account_len,
                           uint8_t *out, uint64_t cap) {
    @autoreleasepool {
        NSString *svc = sigil_keychain_str(service, service_len);
        NSString *acct = sigil_keychain_str(account, account_len);
        if (svc == nil || acct == nil) return -2;
        NSMutableDictionary *query = [sigil_keychain_query(svc, acct) mutableCopy];
        query[(__bridge id)kSecReturnData] = @YES;
        query[(__bridge id)kSecMatchLimit] = (__bridge id)kSecMatchLimitOne;
        CFTypeRef result = NULL;
        OSStatus st = SecItemCopyMatching((__bridge CFDictionaryRef)query, &result);
        if (st == errSecItemNotFound) return -1;
        if (st != errSecSuccess || result == NULL) return -2;
        NSData *data = (__bridge_transfer NSData *)result;
        if (data.length > cap) return -3;
        memcpy(out, data.bytes, data.length);
        return (int64_t)data.length;
    }
}

int64_t sigil_keychain_set(const uint8_t *service, uint64_t service_len,
                           const uint8_t *account, uint64_t account_len,
                           const uint8_t *value, uint64_t value_len) {
    @autoreleasepool {
        NSString *svc = sigil_keychain_str(service, service_len);
        NSString *acct = sigil_keychain_str(account, account_len);
        if (svc == nil || acct == nil) return -2;
        NSDictionary *query = sigil_keychain_query(svc, acct);
        NSData *data = [NSData dataWithBytes:value length:(NSUInteger)value_len];
        OSStatus st = SecItemUpdate((__bridge CFDictionaryRef)query,
                                    (__bridge CFDictionaryRef)@{ (__bridge id)kSecValueData : data });
        if (st == errSecSuccess) return 0;
        if (st != errSecItemNotFound) return -2;
        NSMutableDictionary *add = [query mutableCopy];
        add[(__bridge id)kSecValueData] = data;
        st = SecItemAdd((__bridge CFDictionaryRef)add, NULL);
        return st == errSecSuccess ? 0 : -2;
    }
}

int64_t sigil_keychain_delete(const uint8_t *service, uint64_t service_len,
                              const uint8_t *account, uint64_t account_len) {
    @autoreleasepool {
        NSString *svc = sigil_keychain_str(service, service_len);
        NSString *acct = sigil_keychain_str(account, account_len);
        if (svc == nil || acct == nil) return -2;
        OSStatus st = SecItemDelete(
            (__bridge CFDictionaryRef)sigil_keychain_query(svc, acct));
        return (st == errSecSuccess || st == errSecItemNotFound) ? 0 : -2;
    }
}
