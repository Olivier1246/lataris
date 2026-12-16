#!/usr/bin/env bash
# Sign a release's unsigned APKs on the release machine: the machine that holds the release signing keys
# (docs/ANDROID.md, "Release signing"; docs/RELEASE.md, "Android"). The APKs are the artifact
# lataris-android-unsigned of .github/workflows/release-android.yml's build job (the wallet's APKs, and Lataris
# Miner's: apps/miner), built from the tag with no
# secret; the Android release key stays on this machine and is never uploaded. The steps are the workflow's own
# signing job's: zipalign (16 KB pages), apksigner with the release key, each signature's certificate compared
# with contrib/android-release-cert.sha256, check-apk.sh in release mode, then SHA256SUMS.android.
#
#   apps/mobile/scripts/sign-release.sh --unsigned DIR --out DIR --keystore FILE --store-pass-file FILE
#                                       [--key-pass-file FILE] [--alias NAME] [--version X.Y.Z]
#
#   --unsigned DIR          holds lataris-<version>-arm64-unsigned.apk and lataris-<version>-x86_64-unsigned.apk,
#                           and Lataris Miner's lataris-miner-<version>-arm64-unsigned.apk and
#                           lataris-miner-<version>-x86_64-unsigned.apk (both, or neither: a release without
#                           the miner app is the older shape)
#   --out DIR               receives the same names without "-unsigned" and SHA256SUMS.android over them,
#                           and nothing else; it must not hold any of them yet
#   --keystore FILE         the release keystore (lataris-release.jks)
#   --store-pass-file FILE  a file whose first line is the store password, readable by its owner only; the
#                           password is never an argument, so it reaches neither the process list nor the history
#   --key-pass-file FILE    the same for the key password (default: the store's, as in a PKCS12 keystore)
#   --alias NAME            the key's alias (default: lataris)
#   --version X.Y.Z         default: the workspace's version (Cargo.toml)
#
# Nothing is written to --out unless every check passed: a signature by another certificate, a debug key or an
# APK that breaks the app's rules leaves the directory as it was.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../../.." && pwd)"
# shellcheck source=env.sh
. "$here/env.sh"
# env.sh takes the newest build-tools on the machine; a release is signed with the version the workflows pin
# (ANDROID_BUILD_TOOLS in check.yml and release-android.yml) when the machine has it.
pinned_tools="$ANDROID_HOME/build-tools/36.0.0"
[ ! -x "$pinned_tools/apksigner" ] || PATH="$pinned_tools:$PATH"

fail() { echo "sign-release.sh: $*" >&2; exit 1; }
unsigned="" out="" keystore="" store_pass="" key_pass="" alias="lataris" version=""
while [ $# -gt 0 ]; do
  case "$1" in
    --unsigned) unsigned="${2:?--unsigned needs a directory}"; shift 2 ;;
    --out) out="${2:?--out needs a directory}"; shift 2 ;;
    --keystore) keystore="${2:?--keystore needs a file}"; shift 2 ;;
    --store-pass-file) store_pass="${2:?--store-pass-file needs a file}"; shift 2 ;;
    --key-pass-file) key_pass="${2:?--key-pass-file needs a file}"; shift 2 ;;
    --alias) alias="${2:?--alias needs a name}"; shift 2 ;;
    --version) version="${2:?--version needs a version}"; shift 2 ;;
    *) fail "unknown argument $1" ;;
  esac
done
[ -n "$unsigned" ] && [ -n "$out" ] && [ -n "$keystore" ] && [ -n "$store_pass" ] ||
  fail "usage: sign-release.sh --unsigned DIR --out DIR --keystore FILE --store-pass-file FILE [--key-pass-file FILE] [--alias NAME] [--version X.Y.Z]"
# apksigner reads one line per password from a file, in the order asked: given the same file twice, it looks for
# the key's password on a second line. Without --key-pass it uses the store's password for the key, so the option
# is passed only when the key has a file of its own.
pass_args=(--ks-pass "file:$store_pass")
[ -z "$key_pass" ] || [ "$key_pass" -ef "$store_pass" ] || pass_args+=(--key-pass "file:$key_pass")
[ -n "$version" ] || version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "version '$version' is not X.Y.Z"

[ -f "$keystore" ] || fail "no keystore at $keystore"
for f in "$keystore" "$store_pass" ${key_pass:+"$key_pass"}; do
  [ -f "$f" ] || fail "no file $f"
  mode="$(stat -c %a "$f")"
  case "$mode" in
    [0-7]00) ;;
    *) fail "$f is readable by others (mode $mode): chmod 600 it" ;;
  esac
done

# The certificate every release APK must carry: the tracked file's one line of 64 lowercase hex digits.
cert_file="$root/contrib/android-release-cert.sha256"
expected="$(grep -v '^#' "$cert_file" | tr -d ' \t\r' | grep . || true)"
case "$expected" in
  *[!0-9a-f]* | "") fail "contrib/android-release-cert.sha256 holds no certificate digest (docs/ANDROID.md, \"Release signing\", step 2): nothing was signed" ;;
esac
[ "${#expected}" = 64 ] || fail "contrib/android-release-cert.sha256: one SHA-256, 64 lowercase hex digits"

abis=(arm64 x86_64)
# The apps: the wallet (lataris-<version>-<abi>) and Lataris Miner (lataris-miner-<version>-<abi>), which is signed too
# when its APKs are in the directory, and then both of them must be.
apps=(lataris)
compgen -G "$unsigned/lataris-miner-$version-*-unsigned.apk" >/dev/null && apps+=(lataris-miner)
files=()
for app in "${apps[@]}"; do
  for abi in "${abis[@]}"; do
    [ -f "$unsigned/$app-$version-$abi-unsigned.apk" ] ||
      fail "no $app-$version-$abi-unsigned.apk in $unsigned (release-android.yml's artifact lataris-android-unsigned)"
    files+=("$app-$version-$abi.apk")
  done
done
mkdir -p "$out"
for name in "${files[@]}" SHA256SUMS.android; do
  [ ! -e "$out/$name" ] || fail "$out already holds $name: a release's files are signed once"
done

keytool -list -keystore "$keystore" -alias "$alias" -storepass:file "$store_pass" >/dev/null 2>&1 ||
  fail "keytool cannot open the keystore with alias '$alias' and that store password"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
for name in "${files[@]}"; do
  echo "==> $name"
  zipalign -P 16 -f 4 "$unsigned/${name%.apk}-unsigned.apk" "$tmp/aligned-$name"
  apksigner sign --ks "$keystore" --ks-key-alias "$alias" "${pass_args[@]}" \
    --out "$tmp/$name" "$tmp/aligned-$name"
  # Signed by the release key alone, the certificate the tracked file names.
  certs="$(apksigner verify --print-certs "$tmp/$name")"
  # One line per signer ("Signer #1 certificate SHA-256 digest: ..."; apksigner 37 writes "V3.0 Signer:
  # certificate SHA-256 digest: ...", one line per signature scheme): every one of them must be the release key's.
  digests="$(sed -n -E 's/^(Signer #[0-9]+|V[0-9.]+ Signer:) certificate SHA-256 digest: //p' <<<"$certs" | sort -u)"
  [ "$digests" = "$expected" ] ||
    fail "$name: signer certificates $(tr '\n' ' ' <<<"$digests")are not the one contrib/android-release-cert.sha256 names"
  zipalign -c -P 16 4 "$tmp/$name"
  "$here/check-apk.sh" "$tmp/$name"
done

(cd "$tmp" && sha256sum "${files[@]}" >SHA256SUMS.android)
[ "$(wc -l <"$tmp/SHA256SUMS.android")" = "${#files[@]}" ] || fail "expected ${#files[@]} files (${apps[*]}, arm64 and x86_64)"
for name in "${files[@]}"; do cp "$tmp/$name" "$out/"; done
cp "$tmp/SHA256SUMS.android" "$out/"
echo "sign-release.sh: OK: $out holds the ${#files[@]} APKs and SHA256SUMS.android"
cat "$out/SHA256SUMS.android"
echo "certificate SHA-256 digest: $expected"
