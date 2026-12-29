#!/usr/bin/env bash
# Build a released commit again and compare the result with the released files (AC-CI-9).
#   rebuild.sh <linux|windows|macos> <dir>     <dir> holds the files of the first build, among them
#                                              hearth-<platform>.txt, which says how it was built
# Run it at that commit, on another machine than the first build. It works in a fresh copy of the
# repository at the path of the first build, because Cargo makes the app depend on that path
# (reproducible-env.sh). On a GitHub runner that is this checkout, which must be unused; elsewhere
# you need to be able to create it. No key is needed: signatures sit beside the Linux files.
#
# Linux: the .deb, the AppImage and their SBOMs must be identical, or this fails.
# Windows and macOS: signing and the installer formats differ from run to run
# (docs/contributing/reproducible-builds.md), so the app as compiled is compared, and reported.
# shellcheck source=ci/lib.sh
source "$(dirname "$0")/../lib.sh"
cd "$CI_ROOT" || exit 1
usage="usage: rebuild.sh <linux|windows|macos> <dir>"
platform="${1:?$usage}"
first="$(cd "${2:?$usage}" && pwd)"
info="$first/hearth-$platform.txt"
value() { sed -n "s/^$1=//p" "$info" | tr -d '\r'; }

if [ "$(value commit)" != "$(git rev-parse HEAD)" ]; then
  ci_error "these files were built from $(value commit), not from $(git rev-parse HEAD)"
  exit 1
fi
settings=()
for var in HEARTH_BUILD_COMMIT SOURCE_DATE_EPOCH HEARTH_BUNDLE_MODEL HEARTH_UPDATE_URL HEARTH_UPDATE_CHANNEL \
  HEARTH_ROOT_KEY_ID HEARTH_ROOT_PUBKEY_B64 HEARTH_UPDATER_PUBKEY; do
  settings+=("$var=$(value "$var")")
done
# scripts/version.mjs derives the version from the run number or the tag; repeat that.
version="$(value HEARTH_APP_VERSION)"
case "$version" in
  *-beta.*) settings+=("GITHUB_RUN_NUMBER=${version##*.}" GITHUB_REF_TYPE=branch) ;;
  *) settings+=(GITHUB_REF_TYPE=tag "GITHUB_REF_NAME=v$version") ;;
esac

copy="$(value build-dir)"
if [ "$copy" = "$(pwd -P)" ]; then
  if [ -e dist ] || [ -e apps/desktop/src-tauri/target ] || ! git diff --quiet HEAD; then
    ci_error "$copy has been built in or changed: start from a fresh checkout"
    exit 1
  fi
elif [ -e "$copy" ] || ! mkdir -p "$copy" 2>/dev/null; then
  ci_error "the first build was made in $copy, which cannot be created here: use a container or another machine"
  exit 1
else
  git clone -q --no-local "$CI_ROOT" "$copy"
fi
(cd "$copy" && env -u CI_COMMIT_TAG -u HEARTH_APP_VERSION -u HEARTH_SIGNING_REQUIRED "${settings[@]}" \
  "${HEARTH_PACKAGE_SCRIPT:-ci/desktop/package.sh}" "$platform")

rc=0
compare() {
  if [ "$2" = "$3" ]; then echo "identical: $1 $2"; return; fi
  if [ "$platform" = "linux" ]; then ci_error "differs: $1: $2 first, $3 now"; rc=1
  else ci_notice "differs: $1: $2 first, $3 now"; fi
}
sum() { if [ -f "$1" ]; then sha256sum "$1" | cut -d' ' -f1; else echo missing; fi; }
again="$copy/dist/hearth-$platform.txt"
compare "app before signing" "$(value app-sha256)" "$(sed -n 's/^app-sha256=//p' "$again" | tr -d '\r')"
count=0
while IFS= read -r file; do
  name="$(basename "$file")"
  compare "$name" "$(sum "$file")" "$(sum "$copy/dist/$name")"
  count=$((count + 1))
done < <(find "$first" -maxdepth 1 -type f \( -name '*.deb' -o -name '*.AppImage' -o -name '*.msi' -o -name '*.exe' \
  -o -name '*.dmg' -o -name '*.cdx.json' \) | sort)
[ "$count" -gt 0 ] || { ci_error "no installer in $first"; exit 1; }
[ $rc -eq 0 ] || exit 1
echo "Rebuilt $version for $platform: $count files compared."
