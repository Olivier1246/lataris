#!/usr/bin/env bash
# Put a built release on GitHub as a DRAFT release (docs/RELEASE.md, "Publishing"). A dry run unless --create:
# it checks the directory and prints what it would upload and the gh command, and calls nothing.
#
#   scripts/publish_release.sh [--create] [--dist DIR] [--notes FILE] [--repo OWNER/NAME] [--signers FILE] [VERSION]
#
#   VERSION   default: the workspace's version in Cargo.toml; the tag is vVERSION
#   --dist    the release directory (default dist/): what scripts/release.sh --in-image wrote, with the macOS
#             installers and SHA256SUMS.macos from release-desktop.yml and, when the release has them, the
#             Android APKs and SHA256SUMS.android from release-android.yml, added beside them, and the .sig
#             files of the maintainers who signed (SHA256SUMS.<name>.sig, SHA256SUMS.macos.<name>.sig,
#             SHA256SUMS.android.<name>.sig, latest.json.<name>.sig)
#   --notes   the release notes (default docs/release-notes/VERSION.md)
#   --repo    default lataris-network/lataris
#   --signers the allowed-signers file the signatures are checked against (default contrib/release-signers;
#             take it from a copy of the repository you already trust)
#   --create  call `gh release create … --draft --verify-tag`: the tag must already be on GitHub, nothing is
#             published until a maintainer opens the draft and publishes it
#
# Before anything it checks, and stops on any failure: the notes exist; the directory holds this version's
# Linux tarball; when it holds SHA256SUMS.android, both Android APKs (lataris-VERSION-arm64.apk and
# -x86_64.apk, and Lataris Miner's lataris-miner-VERSION-<abi>.apk when the sums name them) are there and named by it (a release without Android files has neither, and a note says so,
# as for SHA256SUMS.macos); every file matches SHA256SUMS (and SHA256SUMS.macos, SHA256SUMS.android, when
# there); the directory holds nothing those files do not name besides them and their signatures;
# `scripts/release.sh --verify` passes on it (two valid signatures by distinct keys of the signers file): a
# release nobody signed, or one key alone, is never put on GitHub, not even as a draft (that includes
# SHA256SUMS.macos and SHA256SUMS.android when there: two valid signatures of each). With --create, it stops
# if the tag has a release already. Exit status: 0 done (or dry run passed), 1 a check failed, 2 a usage error.
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT="$PWD"
caller_dir="${OLDPWD:-$PWD}"
abs() { case "$1" in /*) echo "$1" ;; *) echo "$caller_dir/$1" ;; esac; }
usage() {
  echo "usage: scripts/publish_release.sh [--create] [--dist DIR] [--notes FILE] [--repo OWNER/NAME] [--signers FILE] [VERSION]" >&2
  exit 2
}
fail() {
  echo "publish_release.sh: $*" >&2
  exit 1
}

create=0 dist="$ROOT/dist" notes="" repo="lataris-network/lataris" version="" signers=()
while [ $# -gt 0 ]; do
  case "$1" in
    --create) create=1; shift ;;
    --dist | --notes | --repo | --signers)
      [ $# -ge 2 ] && [ -n "$2" ] || { echo "publish_release.sh: $1 needs a value" >&2; usage; }
      case "$1" in
        --dist) dist="$(abs "$2")" ;;
        --notes) notes="$(abs "$2")" ;;
        --repo) repo="$2" ;;
        --signers) signers=(--signers "$(abs "$2")") ;;
      esac
      shift 2 ;;
    -*) echo "publish_release.sh: unknown option $1" >&2; usage ;;
    *) [ -z "$version" ] || usage; version="$1"; shift ;;
  esac
done
[ -n "$version" ] || version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] || { echo "publish_release.sh: '$version' is not a version" >&2; exit 2; }
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || { echo "publish_release.sh: --repo wants OWNER/NAME" >&2; exit 2; }
tag="v$version"
notes="${notes:-$ROOT/docs/release-notes/$version.md}"

[ -s "$notes" ] || fail "no release notes for $version: $notes (write docs/release-notes/$version.md first)"
[ -d "$dist" ] || fail "no release directory $dist"
[ -f "$dist/lataris-$version-x86_64-unknown-linux-gnu.tar.gz" ] ||
  fail "$dist is not a release of $version (no lataris-$version-x86_64-unknown-linux-gnu.tar.gz)"
[ -f "$dist/SHA256SUMS" ] || fail "no SHA256SUMS in $dist"

# The files against their sums, and nothing unnamed (the same rules as release.sh --verify).
# The Android APKs are optional as a whole (a release before the Android release key exists has none), but
# never half: with a SHA256SUMS.android, both APKs are there and named by it.
sums=(SHA256SUMS)
if [ -e "$dist/SHA256SUMS.android" ]; then
  # The wallet's two APKs, and Lataris Miner's two (lataris-miner-VERSION-<abi>.apk) when the sums name any of them.
  apps=(lataris)
  ! grep -q " [ *]\?\(\./\)\?lataris-miner-" "$dist/SHA256SUMS.android" || apps+=(lataris-miner)
  for app in "${apps[@]}"; do
    for abi in arm64 x86_64; do
      apk="$app-$version-$abi.apk"
      [ -f "$dist/$apk" ] || fail "no $apk in $dist (release-android.yml's artifact)"
      grep -qE "^[0-9a-fA-F]{64} [ *](\./)?$apk\$" "$dist/SHA256SUMS.android" || fail "SHA256SUMS.android does not name $apk"
    done
  done
  sums+=(SHA256SUMS.android)
fi
[ ! -e "$dist/SHA256SUMS.macos" ] || sums+=(SHA256SUMS.macos)
listed=""
for s in "${sums[@]}"; do
  (cd "$dist" && sha256sum --strict --quiet -c "$s") || fail "the files do not match $s"
  listed+="$(sed -E 's/^[0-9a-fA-F]{64} [ *]//; s#^\./##' "$dist/$s")"$'\n'
done
files=() extra=()
while IFS= read -r name; do
  case "$name" in
    */*) extra+=("$name"); continue ;;
    SHA256SUMS | SHA256SUMS.macos | SHA256SUMS.android | SHA256SUMS.*.sig | latest.json.*.sig) files+=("$name"); continue ;;
  esac
  if grep -qxF -- "$name" <<<"$listed"; then files+=("$name"); else extra+=("$name"); fi
done < <(cd "$dist" && find . -mindepth 1 ! -type d -printf '%P\n' | LC_ALL=C sort)
if [ ${#extra[@]} -gt 0 ]; then
  printf '  %s\n' "${extra[@]}" >&2
  fail "files that SHA256SUMS (or SHA256SUMS.macos, SHA256SUMS.android) does not name are in $dist: remove them"
fi
[ -e "$dist/SHA256SUMS.macos" ] || echo "publish_release.sh: note: no SHA256SUMS.macos: the draft has no macOS installers (release-desktop.yml makes them)"
[ -e "$dist/SHA256SUMS.android" ] || echo "publish_release.sh: note: no SHA256SUMS.android: the draft has no Android APKs (release-android.yml makes them)"

echo "==> signatures (scripts/release.sh --verify)"
verified=1
verify="$("$ROOT/scripts/release.sh" --verify "$dist" ${signers[@]+"${signers[@]}"} 2>&1)" || verified=0
sed 's/^/    /' <<<"$verify"
[ "$verified" = 1 ] ||
  fail "the signatures are NOT verified: sign the release (scripts/release.sh --sign) with two release keys first; nothing was sent"
signed="verified: $(tail -1 <<<"$verify" | sed 's/^release.sh --verify: //')"

echo "==> draft release $tag on $repo: $(wc -l <"$notes") lines of notes from ${notes#"$ROOT"/}, ${#files[@]} files"
for f in "${files[@]}"; do
  printf '    %12s  %s\n' "$(stat -c %s "$dist/$f")" "$f"
done
echo "    signatures: $signed"
cmd=(gh release create "$tag" --repo "$repo" --draft --verify-tag --title "Lataris $version" --notes-file "$notes")
for f in "${files[@]}"; do cmd+=("$dist/$f"); done

if [ "$create" = 0 ]; then
  echo "==> dry run: nothing was sent. With --create this runs:"
  printf '    %q' "${cmd[@]:0:10}"
  echo " <the ${#files[@]} files above>"
  exit 0
fi

command -v gh >/dev/null || fail "gh (GitHub CLI) is needed for --create"
if gh release view "$tag" --repo "$repo" >/dev/null 2>&1; then
  fail "$repo already has a release for $tag: open it on GitHub (gh release upload adds files), or delete the draft first"
fi
echo "==> gh release create $tag (draft)"
"${cmd[@]}"
echo "publish_release.sh: draft $tag created on $repo; read it on GitHub, then publish it"
