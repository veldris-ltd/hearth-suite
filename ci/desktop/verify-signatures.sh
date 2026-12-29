#!/usr/bin/env bash
# Verify the platform signatures of the installers package.sh has just collected (P15.2).
#   verify-signatures.sh <linux|windows|macos> <dist>
# Windows (production mode) and macOS (when signed) are checked by the platform's own tools.
# Test-signed Windows builds are checked by windows-test.yml, which knows the certificate.
# Linux packages get their Sigstore signatures, and their check, in ci/jobs/sign.sh.
set -euo pipefail
platform="${1:?usage: verify-signatures.sh <platform> <dist>}"
dist="${2:?usage: verify-signatures.sh <platform> <dist>}"
shopt -s nullglob

# Every updater artefact has its Tauri signature when the key was there (AC-DESK-6 keeps these
# apart from <file>.cosign.sig).
if [ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  for f in "$dist"/*.msi "$dist"/*.exe "$dist"/*.AppImage "$dist"/*.app.tar.gz; do
    [ -f "$f.sig" ] || { echo "verify-signatures: no updater signature for $f" >&2; exit 1; }
  done
fi

case "$platform" in
  windows)
    if [ "${HEARTH_WIN_SIGN_MODE:-}" = "production" ]; then
      powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass \
        -File ci/desktop/windows-verify.ps1 -Dist "$dist" -Unpack
    fi
    ;;
  macos)
    [ -n "${APPLE_CERTIFICATE:-}" ] || exit 0
    dmgs=("$dist"/*.dmg)
    [ ${#dmgs[@]} -gt 0 ] || { echo "verify-signatures: no dmg in $dist" >&2; exit 1; }
    for dmg in "${dmgs[@]}"; do
      xcrun stapler validate "$dmg"
      # A disk image is assessed as "open"; "install" is for .pkg installers.
      spctl -a -vv -t open --context context:primary-signature "$dmg"
      mount="$(mktemp -d)"
      hdiutil attach -nobrowse -readonly -mountpoint "$mount" "$dmg" >/dev/null
      rc=0
      for app in "$mount"/*.app; do
        { codesign --verify --deep --strict "$app" && xcrun stapler validate "$app" &&
          spctl -a -vv -t exec "$app"; } || rc=1
        # The hardened runtime is a condition of notarisation; check it is on all the same.
        details="$(codesign -d --verbose=2 "$app" 2>&1)"
        grep -q "flags=.*runtime" <<<"$details" || { echo "no hardened runtime: $app" >&2; rc=1; }
        if [ -n "${APPLE_TEAM_ID:-}" ]; then
          grep -q "TeamIdentifier=$APPLE_TEAM_ID" <<<"$details" || { echo "wrong team: $app" >&2; rc=1; }
        fi
      done
      hdiutil detach "$mount" >/dev/null
      [ "$rc" -eq 0 ] || exit 1
    done
    ;;
esac
