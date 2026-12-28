#!/usr/bin/env bash
# Fetch the pinned WordNet 3.1 database (scripts/lexicon/wordnet.lock), verify
# it, and either check or rebuild the production lexicon (P13.4).
#
#   scripts/lexicon/fetch_wordnet.sh [--check|--build]
#
# --check (default) fails if crates/lexicon/data/wordnet-3.1.json is not exactly
# what build_wordnet.py makes from the pinned source. --build rewrites it.
# The download is cached under ${HEARTH_CACHE_DIR:-.cache}/wordnet, keyed by hash.
set -euo pipefail
cd "$(dirname "$0")/../.."

mode="${1:---check}"
case "$mode" in --check | --build) ;; *) echo "usage: $0 [--check|--build]" >&2; exit 2 ;; esac

lock=scripts/lexicon/wordnet.lock
field() { sed -n "s/^$1 = \"\(.*\)\"$/\1/p" "$lock"; }
url="$(field url)"
sha256="$(field sha256)"
integrity="$(field integrity)"
dict="$(field dict)"

cache="${HEARTH_CACHE_DIR:-.cache}/wordnet/$sha256"
tarball="$cache/wordnet.tgz"
mkdir -p "$cache"
if [[ ! -f "$tarball" ]]; then
  curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location --retry 3 -o "$tarball.part" "$url"
  mv "$tarball.part" "$tarball"
fi

echo "$sha256  $tarball" | sha256sum --check --quiet
actual="sha512-$(openssl dgst -sha512 -binary "$tarball" | base64 | tr -d '\n')"
if [[ "$actual" != "$integrity" ]]; then
  echo "fetch_wordnet: integrity mismatch for $tarball" >&2
  exit 1
fi

rm -rf "$cache/x" && mkdir -p "$cache/x"
tar -xzf "$tarball" -C "$cache/x"
python3 scripts/lexicon/build_wordnet.py --dict "$cache/x/$dict" \
  --out crates/lexicon/data/wordnet-3.1.json ${mode/--build/}
