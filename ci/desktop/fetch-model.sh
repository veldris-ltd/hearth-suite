#!/usr/bin/env bash
# Fetch Ember's bundled model for packaging (P13.2, ADR-HS-009, AC-AI-7).
#
# Reads apps/desktop/src-tauri/resources/models/models.lock, downloads the
# pinned `source` once into a cache keyed by the SHA-256, verifies size and
# hash, and places the file next to the lock so Tauri bundles it. A mismatch
# fails the build: a damaged model never ships.
#
# Usage: fetch-model.sh [cache-dir]   (default: $HEARTH_MODEL_CACHE or .cache/models)
set -euo pipefail

models="apps/desktop/src-tauri/resources/models"
lock="$models/models.lock"
cache="${1:-${HEARTH_MODEL_CACHE:-.cache/models}}"

value() { sed -nE "s/^$1 = \"?([^\"]*)\"?$/\1/p" "$lock" | head -n1; }
file="$(value file)"; sha="$(value sha256)"; size="$(value size)"; source="$(value source)"
[ -n "$file" ] && [ -n "$sha" ] && [ -n "$size" ] && [ -n "$source" ] || {
  echo "fetch-model: $lock is missing file, sha256, size or source" >&2; exit 1; }

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1; fi
}
filesize() { wc -c < "$1" | tr -d ' '; }

mkdir -p "$cache"
cached="$cache/$sha.gguf"
if [ -f "$cached" ] && [ "$(filesize "$cached")" = "$size" ] && [ "$(sha256 "$cached")" = "$sha" ]; then
  echo "fetch-model: cache hit for $file ($sha)"
else
  echo "fetch-model: downloading $file"
  curl -fL --retry 4 --retry-delay 5 -o "$cached.part" "$source"
  mv "$cached.part" "$cached"
fi

got_size="$(filesize "$cached")"; got_sha="$(sha256 "$cached")"
if [ "$got_size" != "$size" ] || [ "$got_sha" != "$sha" ]; then
  rm -f "$cached"
  echo "fetch-model: $file does not match models.lock (size $got_size, sha256 $got_sha)" >&2
  exit 1
fi
cp "$cached" "$models/$file"
echo "fetch-model: $file verified ($size bytes, sha256 $sha)"
