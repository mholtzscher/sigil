package main

/*
#include <stdint.h>
#include <stdlib.h>
*/
import "C"

import (
	"bytes"
	"crypto/ed25519"
	"crypto/rsa"
	"crypto/x509"
	"encoding/pem"
	"errors"
	"fmt"
	"io"
	"strings"
	"unicode/utf8"
	"unsafe"

	"filippo.io/age"
	"filippo.io/age/agessh"
	"filippo.io/age/armor"
	"golang.org/x/crypto/ssh"
)

// sigil_age_* C ABI over filippo.io/age (agessh + armor). Codes:
// 0 ok, 1 invalid, 2 too-small, 3 too-large, 4 unsupported public key,
// 5 too many keys, 6 invalid armor, 7 invalid private key,
// 8 unsupported key type, 9 encrypted PEM, 10 unsupported encrypted
// SSH cipher, 11 passphrase required,
// 12 wrong passphrase, 13 no matching keys, 14 decrypt failed,
// 15 encrypt failed, 16 key not encrypted, 18 internal (panic guard).
// Inputs are borrowed zero-copy; output is written only on success.
const (
	cOK = iota
	cInvalid
	cTooSmall
	cTooLarge
	cUnsupportedPub
	cTooManyKeys
	cInvalidArmor
	cInvalidKey
	cUnsupportedType
	cEncryptedPEM
	cEncryptedSSHUnsupported
	cPassRequired
	cWrongPass
	cNoMatch
	cDecryptFailed
	cEncryptFailed
	cNotEncrypted
	cUnused17
	cInternal
)

const (
	maxPlain   = 1024 * 1024
	maxArmor   = 4 * 1024 * 1024
	maxPubKeys = 128 * 1024
	maxKeys    = 100
	maxPrivKey = 256 * 1024
	maxPassphr = 1024 * 1024
)

// guard recovers panics so failures never crash the host process.
func guard(outLen *C.uint64_t, ret *C.int) {
	if recover() != nil {
		*ret = cInternal
		if outLen != nil {
			*outLen = 0
		}
	}
}

func wipe(b []byte) {
	for i := range b {
		b[i] = 0
	}
}

// input returns a zero-copy view of a borrowed input after its cap
// check (3 too large, 1 null-with-length).
func input(p *C.uchar, n C.size_t, max uint64) ([]byte, int) {
	if uint64(n) > max {
		return nil, cTooLarge
	}
	if n == 0 {
		return nil, cOK
	}
	if p == nil {
		return nil, cInvalid
	}
	return unsafe.Slice((*byte)(unsafe.Pointer(p)), int(n)), cOK
}

// setupOut zeroes the length and validates the output buffer.
func setupOut(outLen *C.uint64_t, p *C.uchar, cap C.size_t, max uint64) int {
	if outLen == nil {
		return cInvalid
	}
	*outLen = 0
	if uint64(cap) > max || (cap > 0 && p == nil) {
		return cInvalid
	}
	return cOK
}

func emit(out *C.uchar, outCap C.size_t, outLen *C.uint64_t, data []byte) int {
	if uint64(len(data)) > uint64(outCap) {
		return cTooSmall
	}
	if len(data) > 0 {
		copy(unsafe.Slice((*byte)(unsafe.Pointer(out)), int(outCap)), data)
	}
	*outLen = C.uint64_t(len(data))
	return cOK
}

// parseRecipient: at least type+blob fields, ssh-rsa/ssh-ed25519 only.
func parseRecipient(line string) (age.Recipient, int) {
	f := strings.Fields(line)
	if len(f) < 2 {
		return nil, cInvalid
	}
	if f[0] != "ssh-rsa" && f[0] != "ssh-ed25519" {
		return nil, cUnsupportedPub
	}
	r, err := agessh.ParseRecipient(f[0] + " " + f[1])
	if err != nil {
		return nil, cUnsupportedPub
	}
	return r, cOK
}

// parseKey is the single key path for verify and decrypt: legacy
// encrypted PEM -> 9; unparsable -> 7; unsupported plain type -> 8;
// encrypted with a cipher x/crypto/ssh cannot decrypt -> 10 before
// any passphrase outcome (never retried as a wrong passphrase);
// encrypted -> 11 absent, 1 non-UTF-8
// present, 12 wrong (an encrypted unsupported type with a supported
// cipher fails key decryption for every passphrase in Rust's
// EncryptedKey::decrypt, mapping Unsupported to KeyDecryptionFailed).
// On success it returns the parsed supported key and whether it had
// to be unlocked. A present passphrase on a plain key is ignored.
func parseKey(key, pass []byte, present bool) (any, bool, int) {
	block, _ := pem.Decode(key)
	if block != nil && block.Type != "OPENSSH PRIVATE KEY" && x509.IsEncryptedPEMBlock(block) {
		return nil, false, cEncryptedPEM
	}
	k, err := ssh.ParseRawPrivateKey(key)
	encrypted := false
	if err != nil {
		var missing *ssh.PassphraseMissingError
		if !errors.As(err, &missing) {
			return nil, false, cInvalidKey
		}
		if cipher, ok := opensshCipher(block); ok && cipher != "none" && !goSupportedCipher(cipher) {
			return nil, false, cEncryptedSSHUnsupported
		}
		pubType := ""
		if missing.PublicKey != nil {
			pubType = missing.PublicKey.Type()
		}
		if !present {
			return nil, false, cPassRequired
		}
		if !utf8.Valid(pass) {
			return nil, false, cInvalid
		}
		if pubType != "" && pubType != "ssh-rsa" && pubType != "ssh-ed25519" {
			return nil, false, cWrongPass
		}
		k, err = ssh.ParseRawPrivateKeyWithPassphrase(key, pass)
		if err != nil {
			return nil, false, cWrongPass
		}
		encrypted = true
	}
	switch k.(type) {
	case ed25519.PrivateKey, *ed25519.PrivateKey, *rsa.PrivateKey:
		return k, encrypted, cOK
	}
	return nil, false, cUnsupportedType
}

// opensshCipher reads the cipher name from an OpenSSH private-key
// block: the "openssh-key-v1\0" magic, then the length-prefixed
// cipher/KDF strings ssh.Unmarshal decodes. The decoded PEM bytes are
// this binding's own copy, so they are wiped on every return; the
// returned cipher name is a copy and stays valid.
func opensshCipher(block *pem.Block) (string, bool) {
	if block == nil {
		return "", false
	}
	defer wipe(block.Bytes)
	if block.Type != "OPENSSH PRIVATE KEY" {
		return "", false
	}
	const magic = "openssh-key-v1\x00"
	if !bytes.HasPrefix(block.Bytes, []byte(magic)) {
		return "", false
	}
	var header struct {
		CipherName string
		KdfName    string
		KdfOpts    string
		Rest       []byte `ssh:"rest"`
	}
	if err := ssh.Unmarshal(block.Bytes[len(magic):], &header); err != nil {
		return "", false
	}
	return header.CipherName, true
}

// goSupportedCipher is the cipher set x/crypto/ssh can actually decrypt
// an encrypted OpenSSH key with (passphraseProtectedOpenSSHKey). Every
// other cipher name — including ones other age implementations accept,
// such as aes128-ctr, aes192-ctr and aes256-gcm@openssh.com — reports
// cEncryptedSSHUnsupported instead of being retried as a wrong passphrase.
func goSupportedCipher(cipher string) bool {
	switch cipher {
	case "aes256-cbc", "aes256-ctr":
		return true
	}
	return false
}

// identityOf builds the age identity for decrypt. parseKey's type
// switch is a separate gate because verify_passphrase shares parseKey
// and must report a plain key as not-encrypted (16) without needing
// (or paying for) an identity; merging would move identity-construction
// failures into the verify path.
func identityOf(k any) (age.Identity, bool) {
	switch kk := k.(type) {
	case ed25519.PrivateKey:
		id, err := agessh.NewEd25519Identity(kk)
		return id, err == nil
	case *ed25519.PrivateKey:
		id, err := agessh.NewEd25519Identity(*kk)
		return id, err == nil
	case *rsa.PrivateKey:
		id, err := agessh.NewRSAIdentity(kk)
		return id, err == nil
	}
	return nil, false
}

// preflight trims in place (bytes.TrimSpace is a sub-slice, no copy),
// validates UTF-8, and parses only the armor header.
func preflight(armorBytes []byte) ([]byte, int) {
	if !utf8.Valid(armorBytes) {
		return nil, cInvalidArmor
	}
	trimmed := bytes.TrimSpace(armorBytes)
	if len(trimmed) == 0 {
		return nil, cInvalidArmor
	}
	if _, err := age.ExtractHeader(armor.NewReader(bytes.NewReader(trimmed))); err != nil {
		return nil, cInvalidArmor
	}
	return trimmed, cOK
}

//export sigil_age_canonicalize_public_key
func sigil_age_canonicalize_public_key(key *C.uchar, keyLen C.size_t, out *C.uchar, outCap C.size_t, outLen *C.uint64_t) (ret C.int) {
	defer guard(outLen, &ret)
	if code := setupOut(outLen, out, outCap, maxPubKeys); code != cOK {
		return C.int(code)
	}
	keyBytes, code := input(key, keyLen, maxPubKeys)
	if code != cOK || !utf8.Valid(keyBytes) {
		if code == cOK {
			code = cInvalid
		}
		return C.int(code)
	}
	r, code := parseRecipient(string(keyBytes))
	if code != cOK {
		return C.int(code)
	}
	return C.int(emit(out, outCap, outLen, []byte(r.(fmt.Stringer).String())))
}

//export sigil_age_encrypt
func sigil_age_encrypt(keys *C.uchar, keysLen C.size_t, plaintext *C.uchar, plaintextLen C.size_t, out *C.uchar, outCap C.size_t, outLen *C.uint64_t) (ret C.int) {
	defer guard(outLen, &ret)
	if code := setupOut(outLen, out, outCap, maxArmor); code != cOK {
		return C.int(code)
	}
	keysBytes, code := input(keys, keysLen, maxPubKeys)
	if code != cOK {
		return C.int(code)
	}
	ptBytes, code := input(plaintext, plaintextLen, maxPlain)
	if code != cOK {
		return C.int(code)
	}
	if !utf8.Valid(keysBytes) {
		return cInvalid
	}
	var recipients []age.Recipient
	for _, line := range strings.Split(strings.TrimSuffix(string(keysBytes), "\n"), "\n") {
		if len(recipients) >= maxKeys {
			return cTooManyKeys
		}
		line = strings.TrimSuffix(line, "\r")
		r, code := parseRecipient(line)
		if code != cOK {
			return C.int(code)
		}
		if r.(fmt.Stringer).String() != line {
			return cInvalid
		}
		recipients = append(recipients, r)
	}
	if len(recipients) == 0 {
		return cInvalid
	}
	var buf bytes.Buffer
	aw := armor.NewWriter(&buf)
	w, err := age.Encrypt(aw, recipients...)
	if err != nil {
		return cEncryptFailed
	}
	if _, err := w.Write(ptBytes); err != nil {
		return cEncryptFailed
	}
	if w.Close() != nil || aw.Close() != nil {
		return cEncryptFailed
	}
	return C.int(emit(out, outCap, outLen, buf.Bytes()))
}

//export sigil_age_preflight_armor
func sigil_age_preflight_armor(armorPtr *C.uchar, armorLen C.size_t) (ret C.int) {
	defer guard(nil, &ret)
	armorBytes, code := input(armorPtr, armorLen, maxArmor)
	if code != cOK {
		return C.int(code)
	}
	_, code = preflight(armorBytes)
	return C.int(code)
}

//export sigil_age_verify_passphrase
func sigil_age_verify_passphrase(key *C.uchar, keyLen C.size_t, passphrase *C.uchar, passphraseLen C.size_t) (ret C.int) {
	defer guard(nil, &ret)
	keyBytes, code := input(key, keyLen, maxPrivKey)
	if code != cOK {
		return C.int(code)
	}
	passBytes, code := input(passphrase, passphraseLen, maxPassphr)
	if code != cOK {
		return C.int(code)
	}
	if !utf8.Valid(passBytes) {
		return cInvalid
	}
	_, encrypted, code := parseKey(keyBytes, passBytes, true)
	if code != cOK {
		return C.int(code)
	}
	if encrypted {
		return cOK
	}
	return cNotEncrypted
}

//export sigil_age_decrypt
func sigil_age_decrypt(armorPtr *C.uchar, armorLen C.size_t, key *C.uchar, keyLen C.size_t, hasPassphrase C.uint32_t, passphrase *C.uchar, passphraseLen C.size_t, out *C.uchar, outCap C.size_t, outLen *C.uint64_t) (ret C.int) {
	defer guard(outLen, &ret)
	if code := setupOut(outLen, out, outCap, maxPlain); code != cOK {
		return C.int(code)
	}
	if hasPassphrase > 1 {
		return cInvalid
	}
	armorBytes, code := input(armorPtr, armorLen, maxArmor)
	if code != cOK {
		return C.int(code)
	}
	keyBytes, code := input(key, keyLen, maxPrivKey)
	if code != cOK {
		return C.int(code)
	}
	passBytes, code := input(passphrase, passphraseLen, maxPassphr)
	if code != cOK {
		return C.int(code)
	}
	trimmed, code := preflight(armorBytes)
	if code != cOK {
		return C.int(code)
	}
	k, _, code := parseKey(keyBytes, passBytes, hasPassphrase == 1)
	if code != cOK {
		return C.int(code)
	}
	id, ok := identityOf(k)
	if !ok {
		return cInvalidKey
	}
	r, err := age.Decrypt(armor.NewReader(bytes.NewReader(trimmed)), id)
	if err != nil {
		var noMatch *age.NoIdentityMatchError
		if errors.As(err, &noMatch) {
			return cNoMatch
		}
		return cInvalidArmor
	}
	pt, err := io.ReadAll(io.LimitReader(r, maxPlain+1))
	if err != nil {
		wipe(pt)
		return cDecryptFailed
	}
	if len(pt) > maxPlain {
		wipe(pt)
		return cTooLarge
	}
	code = emit(out, outCap, outLen, pt)
	wipe(pt)
	return C.int(code)
}

func main() {}
