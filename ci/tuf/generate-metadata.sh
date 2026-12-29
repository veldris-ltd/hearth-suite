#!/usr/bin/env bash
# Sign targets.json, the list of released files, for the artifacts in a directory (AC-CI-3,
# AC-REL-6, ADR-HS-010). The channel's committed root files go beside it. snapshot.json and
# timestamp.json are signed later, at publishing (ci/jobs/feed-publish.sh).
#
#   HEARTH_RELEASE_ROLE_SEED  base64 of the channel's 32-byte targets seed. Without it (local
#                             builds, forks, nothing released) an unsigned list is written, which
#                             every client refuses.
#   HEARTH_UPDATE_CHANNEL     beta | stable
#   HEARTH_RELEASE_VERSION    `node scripts/version.mjs tuf` (default: 1)
#   HEARTH_ROOT_KEY_ID, HEARTH_ROOT_PUBKEY_B64  the pins the app was built with, when set: they
#                             must be those of the committed root
#   HEARTH_TUF_ROOT_DIR       where the root files are (default: ci/tuf/root)
#
# Usage: generate-metadata.sh <artifact-dir>
# shellcheck source=ci/lib.sh
source "$(dirname "$0")/../lib.sh"

dir="${1:?usage: generate-metadata.sh <artifact-dir>}"
out="$dir/targets.json"

if [ -n "${HEARTH_RELEASE_ROLE_SEED:-}" ]; then
  channel="${HEARTH_UPDATE_CHANNEL:?HEARTH_UPDATE_CHANNEL is not set}"
  version="${HEARTH_RELEASE_VERSION:-1}"
  roots="$(ci_tuf_roots "$channel")"
  cp "$roots"/*.root.json "$dir/"
  # An app built with other pins would refuse its own updates for ever.
  if [ -n "${HEARTH_ROOT_KEY_ID:-}" ]; then
    baked="$HEARTH_ROOT_KEY_ID ${HEARTH_ROOT_PUBKEY_B64:-}"
    ci_tuf_pin "$roots/1.root.json"
    if [ "$baked" != "$HEARTH_ROOT_KEY_ID $HEARTH_ROOT_PUBKEY_B64" ]; then
      ci_error "HEARTH_ROOT_KEY_ID and HEARTH_ROOT_PUBKEY_B64 are not the pins of $roots/1.root.json"
      exit 1
    fi
  fi
  args=(--dir "$dir" --version "$version" --expires-days 90 --out "$out")
  # Beta apps built before P15.3 know only targets.json; no stable app is that old.
  if [ "$channel" = beta ]; then args+=(--old-clients); fi
  ci_tuf sign "${args[@]}"
  exit 0
fi

# ---- Unsigned fallback (no role seed): emit the shell and warn ---------------
sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | awk '{print $1}'
  else shasum -a 256 "$1" | awk '{print $1}'; fi
}

filesize() { wc -c <"$1" | tr -d ' '; }

targets=""
for f in "$dir"/*; do
  [ -f "$f" ] || continue
  case "$f" in *.json | *.sig | *.pem | *.sha256) continue ;; esac
  name="$(basename "$f")"
  entry=$(printf '    "%s": { "hashes": { "sha256": "%s" }, "length": %s }' \
    "$name" "$(sha256 "$f")" "$(filesize "$f")")
  if [ -z "$targets" ]; then targets="$entry"; else targets="$targets,
$entry"; fi
done

cat >"$out" <<JSON
{
  "signed": {
    "_type": "targets",
    "spec_version": "1.0.0",
    "version": 1,
    "targets": {
$targets
  }
  },
  "signatures": []
}
JSON

echo "Wrote UNSIGNED TUF targets metadata: $out"
echo "::warning::TUF metadata is UNSIGNED (HEARTH_RELEASE_ROLE_SEED not set); clients will refuse it."
