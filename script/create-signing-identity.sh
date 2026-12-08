#!/usr/bin/env bash
#
# Give Eevee a stable code-signing identity, once, so that rebuilding her stops
# revoking every macOS permission she has.
#
# WHY THIS EXISTS
#
# `/Applications/E.E.V.E.E.app` is ad-hoc signed: `tauri.conf.json` sets
# `"signingIdentity": "-"`, which is codesign's ad-hoc token. An ad-hoc
# signature has no stable identity, so macOS pins every TCC (privacy) grant to
# the binary's CDHash — and the CDHash changes on every single build. So every
# run of `build_and_run.sh` silently revokes Microphone, Calendar, Documents and
# Desktop access, and the next thing that touches a protected folder does not
# fail: it parks in `open()` in the kernel, waiting on a consent decision nobody
# is going to answer.
#
# That is not theoretical. It was diagnosed on 2026-08-04 and left unfixed, and
# on 2026-08-05 the 15:43 reinstall did it again: from 15:43 until the following
# evening every background deputy that tried to read `goals.md` hung, was
# collected as a dead worker, and the hour's standing-goals pass did nothing.
#
# WHAT THIS DOES
#
# Creates a self-signed code-signing certificate called "Eevee Dev" in the login
# keychain, trusts it for code signing, and points `tauri.conf.json` at it.
# Grants then bind to a name instead of a hash and survive every future rebuild.
# You approve each permission one final time after the next build.
#
# WHY EEVEE DID NOT RUN THIS HERSELF
#
# It writes a private key into your login keychain. Keychain entries are one of
# the two things she does not do without you — the other is spending money. She
# wrote it, checked it, and left it for your yes.
#
# Run it once:    bash script/create-signing-identity.sh
# Then rebuild:   bash script/build_and_run.sh
#
set -euo pipefail

IDENTITY_NAME="${EEVEE_SIGNING_IDENTITY:-Eevee Dev}"
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TAURI_CONF="$ROOT_DIR/apps/desktop/tauri.conf.json"
# Overridable only so this script can be run end to end against a throwaway
# keychain before it is ever pointed at his real one. It defaults to the login
# keychain and nothing but a test ever sets it.
KEYCHAIN="${EEVEE_SIGNING_KEYCHAIN:-$HOME/Library/Keychains/login.keychain-db}"

say() { printf '%s\n' "$*"; }
fail() { printf 'ERROR: %s\n' "$*" >&2; exit 1; }

[ "$(uname -s)" = "Darwin" ] || fail "macOS only; this is a codesign/TCC problem."
[ -f "$TAURI_CONF" ] || fail "not in the Eevee checkout: $TAURI_CONF is missing"

# Idempotent. Running this twice must not leave two certificates with the same
# common name in the keychain — codesign would then refuse the ambiguity and the
# build would break in a way that looks nothing like its cause.
#
# The existence test is `find-certificate`, NOT `find-identity -v`. That
# distinction is the whole bug: `-v` means "valid", and a certificate that is
# imported but not yet trusted is not valid. So the first run — which imported
# the key and then died on the trust step — left a real certificate behind that
# the guard could not see, and the next run would have created a SECOND one with
# the same common name. That is precisely the ambiguity this block exists to
# prevent, and the guard was the thing introducing it.
if /usr/bin/security find-certificate -c "$IDENTITY_NAME" "$KEYCHAIN" >/dev/null 2>&1; then
  say "\"$IDENTITY_NAME\" already exists in the keychain; not creating a second one."
else
  workdir="$(mktemp -d)"
  trap 'rm -rf "$workdir"' EXIT

  say "Creating a self-signed code-signing certificate: $IDENTITY_NAME"

  # codeSigning EKU and a digitalSignature key usage are what make
  # `find-identity -p codesigning` list it at all. basicConstraints CA:false
  # keeps it from being usable as an authority for anything else.
  /usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 3650 \
    -keyout "$workdir/key.pem" -out "$workdir/cert.pem" \
    -subj "/CN=$IDENTITY_NAME" \
    -addext "basicConstraints=critical,CA:false" \
    -addext "keyUsage=critical,digitalSignature" \
    -addext "extendedKeyUsage=critical,codeSigning" >/dev/null 2>&1 \
    || fail "openssl could not create the certificate"

  # The PKCS#12 is a container that exists for one hop — openssl writes it,
  # `security import` reads it, and the file is deleted seconds later with the
  # rest of $workdir. It still needs a real passphrase, and that is not a
  # nicety.
  #
  # This script asked for an empty one (`-passout pass:` / `-P ""`), and macOS
  # rejects the result outright:
  #
  #     SecKeychainItemImport: MAC verification failed during PKCS12 import
  #     (wrong password?)
  #
  # An empty passphrase makes openssl derive the integrity MAC from an empty
  # key, and the Security framework will not verify that — so the import failed,
  # `fail` fired, and the run stopped one step before the thing it exists to do.
  # Verified on 2026-08-06 against a throwaway keychain: byte-identical
  # certificate, empty passphrase refused, random passphrase imports and
  # `find-identity` then lists it. Nobody had run this yet, so nobody had found
  # out — the whole point of the script is that he runs it once, and once was
  # going to be a failure.
  #
  # Random rather than a literal so that a p12 surviving a crashed run is not a
  # private key sitting under a passphrase that is printed in this file.
  transport_pass="$(/usr/bin/openssl rand -hex 16)" \
    || fail "openssl could not generate a transport passphrase"

  # `-legacy` first for OpenSSL 3, which otherwise writes AES-256 PKCS#12 that
  # older Security framework builds will not read. Apple's own /usr/bin/openssl
  # is LibreSSL 3.3.6, which has no such flag and whose default output imports
  # fine — so on this machine the first branch always fails and the second
  # always runs. Both are kept: the flag is right where it is understood, and
  # the fallback is what actually executes here.
  /usr/bin/openssl pkcs12 -export -legacy \
    -inkey "$workdir/key.pem" -in "$workdir/cert.pem" \
    -out "$workdir/identity.p12" -passout "pass:$transport_pass" >/dev/null 2>&1 \
    || /usr/bin/openssl pkcs12 -export \
         -inkey "$workdir/key.pem" -in "$workdir/cert.pem" \
         -out "$workdir/identity.p12" -passout "pass:$transport_pass" >/dev/null 2>&1 \
    || fail "openssl could not package the identity"

  # -T /usr/bin/codesign lets codesign use the key without prompting for the
  # keychain password on every build. Without it the first build of every login
  # session stops on a dialog, which on an unattended machine is the same hang
  # this script exists to remove.
  /usr/bin/security import "$workdir/identity.p12" \
    -k "$KEYCHAIN" -P "$transport_pass" -T /usr/bin/codesign -T /usr/bin/security \
    || fail "could not import the identity into the login keychain"

  # The key must be usable without a prompt, or the first unattended build of
  # each session stops dead.
  /usr/bin/security set-key-partition-list -S apple-tool:,apple:,codesign: \
    -s -k "" "$KEYCHAIN" >/dev/null 2>&1 || true
fi

# Explicit trust is NOT required, and this script used to die insisting it was.
#
# Two failed runs taught this the hard way. The original wrote trust settings to
# /Library/Keychains/System.keychain with `-d`, which needs root while nothing
# here elevates — "SecCertificateAddToKeychain: Write permissions error", after
# announcing a password prompt that never came. Moving it to the user domain
# then hit `SecTrustSettingsSetTrustSettings: One or more parameters passed to a
# function were not valid`, because `-r trustAsRoot` may only be applied to
# NON-root certificates and this one is self-signed.
#
# The third attempt was to check the premise, and the premise was wrong:
# codesign signs perfectly well with this identity untrusted. Trust settings
# govern chain VALIDATION — whether the system will believe a signature it did
# not make. Signing only needs the private key, which is already in the login
# keychain. And TCC pins its grants to the signing identity recorded in the
# binary's designated requirement, which is stable as long as the certificate
# is, trusted or not. Trust buys nothing this script exists for.
#
# It is still attempted, because a trusted identity is what makes
# `security find-identity -v` list it and stops other tooling looking askance at
# it. `trustRoot` is the correct result type for a self-signed certificate.
# Best-effort by design: a failure is a note, never the end of the run.
if /usr/bin/security find-identity -v -p codesigning 2>/dev/null | grep -qF "\"$IDENTITY_NAME\""; then
  say "\"$IDENTITY_NAME\" is already trusted for code signing."
else
  trustdir="$(mktemp -d)"
  trap 'rm -rf "$trustdir"' EXIT
  if /usr/bin/security find-certificate -c "$IDENTITY_NAME" -p "$KEYCHAIN" \
       > "$trustdir/cert.pem" 2>/dev/null \
     && [ -s "$trustdir/cert.pem" ] \
     && /usr/bin/security add-trusted-cert -r trustRoot -p codeSign \
          -k "$KEYCHAIN" "$trustdir/cert.pem" >/dev/null 2>&1; then
    say "Marked \"$IDENTITY_NAME\" as trusted for code signing."
  else
    say "Note: could not mark \"$IDENTITY_NAME\" trusted, which does not matter —"
    say "      codesign uses it anyway. Verifying that directly below."
  fi
fi

# Verify by DOING it, not by asking a proxy.
#
# The old check was `security find-identity -v -p codesigning`, where -v means
# "valid" — a property that depends on trust settings this script no longer
# needs. It would have failed here while the identity worked fine. So the test
# is now the actual question: can codesign produce a signature with this
# identity? Signing a throwaway copy of a system binary answers it exactly, and
# touches nothing outside a temp directory.
verifydir="$(mktemp -d)"
trap 'rm -rf "${trustdir:-}" "$verifydir"' EXIT
/bin/cp /bin/echo "$verifydir/signing-probe"
/usr/bin/codesign -f -s "$IDENTITY_NAME" "$verifydir/signing-probe" >/dev/null 2>&1 \
  || fail "codesign could not sign with \"$IDENTITY_NAME\"; the identity is unusable"
# Captured into a variable rather than piped into `grep -q`, and that is not a
# style choice. `grep -q` exits the moment it matches, which closes the pipe;
# codesign then dies of SIGPIPE, and `set -o pipefail` reports the PIPELINE as
# failed — so a successful match read as "signed by something else". The check
# was inverted by its own plumbing.
probe_description="$(/usr/bin/codesign -dvv "$verifydir/signing-probe" 2>&1 || true)"
case "$probe_description" in
  *"Authority=$IDENTITY_NAME"*) ;;
  *) fail "the probe was signed by something other than \"$IDENTITY_NAME\"" ;;
esac
say "Verified: codesign produces signatures as \"$IDENTITY_NAME\"."

# (The identity was verified above by signing a probe with it, which asks the
# real question rather than the trust-dependent `find-identity -v` proxy.)

# Point the build at it. Checked rather than assumed: a silent no-op here would
# leave the app ad-hoc signed while this script reported success.
if grep -qF "\"signingIdentity\": \"$IDENTITY_NAME\"" "$TAURI_CONF"; then
  say "tauri.conf.json already signs with \"$IDENTITY_NAME\"."
else
  /usr/bin/sed -i '' \
    "s/\"signingIdentity\": \"[^\"]*\"/\"signingIdentity\": \"$IDENTITY_NAME\"/" \
    "$TAURI_CONF"
  grep -qF "\"signingIdentity\": \"$IDENTITY_NAME\"" "$TAURI_CONF" \
    || fail "could not update signingIdentity in $TAURI_CONF — edit it by hand"
  say "tauri.conf.json now signs with \"$IDENTITY_NAME\"."
fi

cat <<EOF

Done. What happens next:

  1. bash script/build_and_run.sh
  2. macOS asks once more for Microphone, Calendar and Documents/Desktop access.
     Say yes to each. This is the last time a rebuild will ask.
  3. Every later build keeps those grants, because they are now pinned to the
     name "$IDENTITY_NAME" and not to a hash that changes.

To undo: delete "$IDENTITY_NAME" in Keychain Access and set signingIdentity in
apps/desktop/tauri.conf.json back to "-".
EOF
