#!/usr/bin/env bash
# Sign every release artifact (AC-CI-3): Sigstore keyless signatures (GitHub
# OIDC, or GitLab's SIGSTORE_ID_TOKEN), TUF-signed release metadata (ML-DSA-65
# role key), and a hard failure if any artifact is left unsigned.
#   sign.sh <artifact-dir>
# Sigstore output is <file>.cosign.sig / <file>.cosign.pem, so it never collides
# with the Tauri updater signature <file>.sig that ci/desktop/package.sh keeps.
# shellcheck source=ci/lib.sh
source "$(dirname "$0")/../lib.sh"
cd "$CI_ROOT" || exit 1
dir="${1:?usage: sign.sh <artifact-dir>}"
ci_need cosign
shopt -s nullglob
files=("$dir"/*)
[ ${#files[@]} -gt 0 ] || { ci_error "no artifacts in $dir"; exit 1; }
for f in "${files[@]}"; do
  case "$f" in *.cdx.json) ;; *.sha256|*.sig|*.pem|*.json) continue ;; esac
  cosign sign-blob --yes --output-signature "$f.cosign.sig" --output-certificate "$f.cosign.pem" "$f"
done
# A signed release never falls back to an unsigned list of files.
if [ "${HEARTH_SIGNING_REQUIRED:-false}" = "true" ] && [ -z "${HEARTH_RELEASE_ROLE_SEED:-}" ]; then
  ci_error "a signed release needs HEARTH_RELEASE_ROLE_SEED"
  exit 1
fi
# The TUF metadata version is this build's app version as an integer (P13.3,
# scripts/version.mjs), the same number package.sh baked in as the rollback floor.
HEARTH_RELEASE_VERSION="${HEARTH_RELEASE_VERSION:-$(node scripts/version.mjs tuf)}" \
  ./ci/tuf/generate-metadata.sh "$dir"
# What the updater reads to find its installer (ci/tuf/tauri-manifest.mjs).
if [ -n "${HEARTH_RELEASE_ROLE_SEED:-}" ]; then
  version="$(node scripts/version.mjs build)"
  notes="$(node scripts/release-notes.mjs "$version")"
  node ci/tuf/tauri-manifest.mjs --dir "$dir" --version "$version" --notes "$notes" \
    --base-url "${HEARTH_UPDATE_URL:-}" --channel "$HEARTH_UPDATE_CHANNEL"
fi
# AC-CI-3, AC-DESK-6: every artifact must carry a signature that verifies as this pipeline's.
if [ "$(ci_platform)" = "gitlab" ]; then
  identity="https://${CI_CONFIG_REF_URI:-}"; issuer="${CI_SERVER_URL:-}"
else
  identity="https://github.com/${GITHUB_WORKFLOW_REF:-}"; issuer="https://token.actions.githubusercontent.com"
fi
rc=0
# AC-CI-10: every released file has its SBOM.
for f in "$dir"/*.{msi,exe,dmg,AppImage,deb,app.tar.gz} "$dir"/libhearth_ffi.*; do
  case "$f" in *.sha256|*.sig|*.pem|*.json) continue ;; esac
  [ -f "$f.cdx.json" ] || { ci_error "no SBOM: $f"; rc=1; }
done
for f in "${files[@]}"; do
  case "$f" in *.cdx.json) ;; *.sha256|*.sig|*.pem|*.json) continue ;; esac
  if [ ! -f "$f.cosign.sig" ] || [ ! -f "$f.cosign.pem" ]; then
    ci_error "unsigned artifact: $f"; rc=1
  elif ! cosign verify-blob --signature "$f.cosign.sig" --certificate "$f.cosign.pem" \
    --certificate-identity "$identity" --certificate-oidc-issuer "$issuer" "$f"; then
    ci_error "signature does not verify: $f"; rc=1
  fi
  # A signed release also needs Tauri's updater signature, under its own name.
  if [ "${HEARTH_SIGNING_REQUIRED:-false}" = "true" ]; then
    case "$f" in *.msi|*.exe|*.AppImage|*.app.tar.gz)
      [ -f "$f.sig" ] || { ci_error "no updater signature: $f"; rc=1; } ;;
    esac
  fi
done
exit $rc
