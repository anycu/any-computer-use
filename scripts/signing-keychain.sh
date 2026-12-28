#!/usr/bin/env bash
# Makes a temporary keychain with one code signing identity in it, and prints the identity's SHA-1.
# For the release workflow and the tests: no other keychain, and no keychain setting, is touched.
#
#   ANYCU_CERT_PASSWORD=… scripts/signing-keychain.sh <new keychain file> <identity.p12>
#   scripts/signing-keychain.sh <new keychain file>      a throwaway self-signed identity, for test builds
#
# Sign with it: ANYCU_SIGN_KEYCHAIN=<file> ANYCU_SIGN_ID=<SHA-1>. On macOS 26 codesign says "no identity found" unless
# the keychain is also in the search list (`security list-keychains`); macOS 27 needs only the file. Remove it: security delete-keychain <file>
set -euo pipefail
KEYCHAIN="${1:?usage: signing-keychain.sh <new keychain file> [identity.p12]}"
P12="${2:-}"
[[ ! -e "$KEYCHAIN" ]] || { echo "signing-keychain: $KEYCHAIN already exists" >&2; exit 1; }
[[ "$KEYCHAIN" == /* ]] || { echo "signing-keychain: give the full path of the keychain file" >&2; exit 1; }
umask 077
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
# macOS's own openssl: `security import` can't read the .p12 files of newer ones.
ssl() { /usr/bin/openssl "$@"; }

if [[ -z "$P12" ]]; then
  P12="$TMP/identity.p12"
  ANYCU_CERT_PASSWORD="$(ssl rand -hex 24)"
  export ANYCU_CERT_PASSWORD
  ssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj "/CN=AnyCU throwaway test identity" \
    -addext "basicConstraints=critical,CA:false" -addext "keyUsage=critical,digitalSignature" \
    -addext "extendedKeyUsage=critical,codeSigning" -keyout "$TMP/key.pem" -out "$TMP/cert.pem" 2>/dev/null
  ssl pkcs12 -export -inkey "$TMP/key.pem" -in "$TMP/cert.pem" -out "$P12" -passout env:ANYCU_CERT_PASSWORD
fi

PASS="$(ssl rand -hex 24)"
{
  security create-keychain -p "$PASS" "$KEYCHAIN"
  security set-keychain-settings "$KEYCHAIN" # no lock while a long build runs
  security unlock-keychain -p "$PASS" "$KEYCHAIN"
  security import "$P12" -k "$KEYCHAIN" -f pkcs12 -P "${ANYCU_CERT_PASSWORD:?}" -T /usr/bin/codesign
  # Lets codesign use the key without a dialog.
  security set-key-partition-list -S apple-tool:,apple: -s -k "$PASS" "$KEYCHAIN"
} >/dev/null
SHA="$(security find-identity -p codesigning "$KEYCHAIN" | awk '$2 ~ /^[0-9A-F]+$/ && length($2) == 40 { print $2 }' | sort -u)"
[[ "$SHA" =~ ^[0-9A-F]{40}$ ]] || { echo "signing-keychain: the .p12 must hold exactly one code signing identity" >&2; exit 1; }
echo "$SHA"
