#!/usr/bin/env bash
# Check the provenance and SBOM attestations of released files (AC-CI-10).
#   verify-attestations.sh <dir> [owner/repo]     default: veldris-ltd/hearth-suite
# <dir> holds the downloaded files. Needs the GitHub CLI, signed in.
set -euo pipefail
dir="${1:?usage: verify-attestations.sh <dir> [owner/repo]}"
repo="${2:-veldris-ltd/hearth-suite}"
shopt -s nullglob
rc=0 count=0
for file in "$dir"/*.{msi,exe,dmg,AppImage,deb,app.tar.gz} "$dir"/libhearth_ffi.{a,so}; do
  [ -f "$file" ] || continue
  count=$((count + 1))
  for type in https://slsa.dev/provenance/v1 https://cyclonedx.org/bom; do
    if gh attestation verify "$file" --repo "$repo" --predicate-type "$type" >/dev/null; then
      echo "ok: $(basename "$file") $type"
    else
      echo "FAILED: $(basename "$file") $type" >&2
      rc=1
    fi
  done
done
[ "$count" -gt 0 ] || { echo "no released files in $dir" >&2; exit 1; }
exit $rc
