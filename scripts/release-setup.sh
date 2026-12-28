#!/usr/bin/env bash
# For the maintainer, once: gives a GitHub repository the "AnyCU" signing identity, so its release workflow can sign.
#
#   scripts/release-setup.sh <owner/repository> [--dry-run]
#
# It sets two secrets in the repository's environment "release", ANYCU_CERT_P12 (the certificate and its private key, base64) and
# ANYCU_CERT_PASSWORD (generated here, shown nowhere). The keychain is only read; macOS asks before it lets the
# key out. ANYCU_SETUP_KEYCHAIN: another keychain than the login one (tests).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
die() { echo "release-setup: $1" >&2; exit 1; }
REPO="" DRY=""
for a in "$@"; do
  case "$a" in
    --dry-run) DRY=1 ;;
    -*) die "unknown option $a" ;;
    *) [[ -z "$REPO" ]] || die "one repository only"; REPO="$a" ;;
  esac
done
[[ "$REPO" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die "usage: scripts/release-setup.sh <owner/repository> [--dry-run]"
KEYCHAIN="${ANYCU_SETUP_KEYCHAIN:-$HOME/Library/Keychains/login.keychain-db}"
# The certificate install.sh accepts: any other would make releases that nobody can install.
WANT="$(sed -nE 's/^  cert="([0-9a-f]{40})"$/\1/p' "$ROOT/install.sh")"
[[ -n "$WANT" ]] || die "no certificate hash in install.sh"

cat <<TEXT
This gives the GitHub repository $REPO the identity that signs AnyCU:
  1. exports the identities of $KEYCHAIN into a private temporary folder (macOS asks you to allow it);
  2. keeps only the one with the certificate $WANT, under a new random password;
  3. sets the secrets ANYCU_CERT_P12 and ANYCU_CERT_PASSWORD in the environment "release" of $REPO,
     replacing any that are there;
  4. deletes the temporary folder.
A run gets them only for a v* tag and after a required reviewer of that environment approves it.
TEXT
if [[ -n "$DRY" ]]; then echo "Dry run: nothing was exported or sent."; exit 0; fi
printf 'Type "yes" to go on: '
read -r answer || true
[[ "$answer" == yes ]] || die "stopped; nothing was exported or sent"
gh auth status >/dev/null 2>&1 || die "gh is not signed in (gh auth login)"
# Without these two rules anyone who can push a workflow could sign as AnyCU.
rules="$(gh api "repos/$REPO/environments/release" --jq '[.protection_rules[].type] | join(" ")' 2>/dev/null)" || die "$REPO has no environment \"release\" (docs/releasing.md); nothing was sent"
[[ " $rules " == *" required_reviewers "* ]] || die "the environment \"release\" has no required reviewer; nothing was sent"
tags="$(gh api "repos/$REPO/environments/release/deployment-branch-policies" --jq '[.branch_policies[] | "\(.type):\(.name)"] | join(" ")' 2>/dev/null)" || tags=""
[[ "$tags" == "tag:v*" ]] || die "the environment \"release\" must accept the tags v* and nothing else (it has: ${tags:-every branch and tag}); nothing was sent"

umask 077
TMP="$(mktemp -d)"
chmod 700 "$TMP"
trap 'rm -rf "$TMP"' EXIT
trap 'exit 1' HUP INT TERM
# macOS's own openssl: it and `security` read each other's .p12 files.
ssl() { /usr/bin/openssl "$@"; }

# `security` can only export all identities at once, and takes the password as an argument, which other programs of
# this user can see for a moment: so this one is only for the temporary file.
ONCE="$(ssl rand -hex 24)"
security export -k "$KEYCHAIN" -t identities -f pkcs12 -P "$ONCE" -o "$TMP/all.p12" >/dev/null || die "the export was refused; nothing was sent"
export ONCE
ssl pkcs12 -in "$TMP/all.p12" -passin env:ONCE -nodes -out "$TMP/all.pem" 2>/dev/null || die "could not read the export; nothing was sent"
# One file for each certificate and each key.
awk -v dir="$TMP" '
  /^-----BEGIN CERTIFICATE-----/ { out = dir "/" ++n ".cert" }
  /^-----BEGIN .*PRIVATE KEY-----/ { out = dir "/" ++n ".key" }
  out { print > out }
  /^-----END / { close(out); out = "" }' "$TMP/all.pem"

CERT="" KEY=""
for f in "$TMP"/*.cert; do
  [[ -e "$f" ]] || continue
  sha="$(ssl x509 -in "$f" -noout -fingerprint -sha1 | sed 's/.*=//; s/://g' | tr 'A-F' 'a-f')"
  [[ "$sha" == "$WANT" ]] && CERT="$f"
done
[[ -n "$CERT" ]] || die "the certificate $WANT is not in $KEYCHAIN; nothing was sent"
PUBLIC="$(ssl x509 -in "$CERT" -noout -pubkey)"
for f in "$TMP"/*.key; do
  [[ -e "$f" ]] || continue
  [[ "$(ssl pkey -in "$f" -pubout)" == "$PUBLIC" ]] && KEY="$f"
done
[[ -n "$KEY" ]] || die "the certificate's private key is not in $KEYCHAIN; nothing was sent"

PASSWORD="$(ssl rand -hex 24)"
export PASSWORD
ssl pkcs12 -export -inkey "$KEY" -in "$CERT" -name AnyCU -passout env:PASSWORD -out "$TMP/identity.p12"
base64 < "$TMP/identity.p12" | gh secret set ANYCU_CERT_P12 --env release --repo "$REPO"
printf %s "$PASSWORD" | gh secret set ANYCU_CERT_PASSWORD --env release --repo "$REPO"
echo "Done. Keep a backup of the identity somewhere safe: if it is lost, no new version can update the installed ones."
