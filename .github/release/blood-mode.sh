# shellcheck shell=bash
# shellcheck disable=SC2034 # blood_macos is consumed by the sourcing script
# Shared SIGIL_BLOOD_MACOS gate for sign-macos.sh, sign.sh, feed.sh and
# verify-artifacts.sh. Source this file (via BASH_SOURCE) before reading
# any credential or writing any file. It sets blood_macos=1 only for an
# explicit check build (SIGIL_BLOOD_MACOS=1 with CHANNEL=check); every
# other set value of the flag, and dev/stable/unset CHANNEL in Blood
# mode, fail closed. Unset/empty flag means default Rune mode.
blood_macos=0
case ${SIGIL_BLOOD_MACOS:-} in
  '') ;;
  1) blood_macos=1 ;;
  *) echo 'SIGIL_BLOOD_MACOS must be unset, empty, or 1' >&2; exit 1 ;;
esac
if (( blood_macos )); then
  [[ ${CHANNEL:-} == check ]] || { echo 'SIGIL_BLOOD_MACOS=1 requires CHANNEL=check' >&2; exit 1; }
fi