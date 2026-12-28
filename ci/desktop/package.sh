#!/usr/bin/env bash
# Build the Hearth Suite desktop installers for the host platform via Tauri and stage
# them (with checksums) into ./dist for the sign stage (P2.7, AC-DESK-1).
#
# Produces, per platform:
#   linux   -> .AppImage + .deb
#   windows -> .msi + .exe (NSIS)
#   macos   -> .dmg + .app
#
# Code signing is driven by tauri.conf.json + the signing environment variables
# (TAURI_SIGNING_*, APPLE_*, and the Windows certificate) provisioned on the
# release runners; unsigned local runs still produce installers for testing.
set -euo pipefail

platform="${1:?usage: package.sh <linux|windows|macos>}"

# Workspace dependencies (no-op when already installed by the job).
pnpm install --frozen-lockfile

# Versions (P13.3, AC-REL-4), all from the workspace version (scripts/version.mjs):
#   HEARTH_APP_VERSION    the app and installer version: X.Y.Z on a tag build,
#                         X.Y.Z-beta.<run number> on other CI builds, X.Y.Z locally
#   HEARTH_BUILD_VERSION  the integer TUF metadata version of that app version: the
#                         rollback floor baked into the updater (updater.rs) and the
#                         version ci/tuf/generate-metadata.sh signs
# An explicit HEARTH_APP_VERSION must be the version this build would carry anyway.
derived_version="$(node scripts/version.mjs build)"
if [ -n "${HEARTH_APP_VERSION:-}" ] && [ "$HEARTH_APP_VERSION" != "$derived_version" ]; then
  echo "package.sh: HEARTH_APP_VERSION $HEARTH_APP_VERSION differs from $derived_version (scripts/version.mjs)" >&2
  exit 1
fi
HEARTH_APP_VERSION="$derived_version"
HEARTH_BUILD_VERSION="$(node scripts/version.mjs tuf "$HEARTH_APP_VERSION")"
export HEARTH_APP_VERSION HEARTH_BUILD_VERSION
echo "package.sh: version $HEARTH_APP_VERSION (TUF $HEARTH_BUILD_VERSION)"
# AC-LAUNCH-6: no build without release notes in CHANGELOG.md.
node scripts/release-notes.mjs --check "$HEARTH_APP_VERSION"

# Build stamp shown in Settings > About (AC-WIN-1): the short commit this build
# came from.
if [ -z "${HEARTH_BUILD_COMMIT:-}" ]; then
  sha="${GITHUB_SHA:-${CI_COMMIT_SHA:-$(git rev-parse HEAD 2>/dev/null || echo unknown)}}"
  HEARTH_BUILD_COMMIT="${sha:0:7}"
fi
export HEARTH_BUILD_COMMIT

# 1. Frontend bundle (Vite) into apps/desktop/dist. The `...` suffix builds the
#    desktop package's workspace dependencies (design-system tokens, etc.) first.
pnpm --filter "@hearth/desktop..." build

# 2. Icons, generate the platform icon set when the binary icons are absent
#    (they are git-ignored). The source is the 1024x1024 brand icon produced from
#    the @hearth/design-system SVG master (`build:icons`), shared with mobile.
#    `pnpm exec` runs inside apps/desktop, so the path is relative to it.
icons_dir="apps/desktop/src-tauri/icons"
if [ ! -f "$icons_dir/icon.ico" ] || [ ! -f "$icons_dir/icon.icns" ]; then
  pnpm --filter @hearth/desktop exec tauri icon ../mobile/resources/icon.png
fi

# 2b. Ember's model (P13.2, ADR-HS-009). With HEARTH_BUNDLE_MODEL=1, fetch and
#     verify the pinned GGUF (ci/desktop/fetch-model.sh). Linux and macOS bundle
#     it as a Tauri resource. Windows installers cannot hold a single 2.4 GB
#     file (MSI cabinets and NSIS data stop at 2 GB), so on Windows the model is
#     staged beside the installer in dist/models/ and the app reads it from
#     %APPDATA%\Hearth\models; ADR-HS-009 records this pending a decision.
#     Without the flag, only models.lock ships and Ember reports "not installed".
models_dir="apps/desktop/src-tauri/resources/models"
sidecar=""
if [ "${HEARTH_BUNDLE_MODEL:-0}" = "1" ]; then
  ci/desktop/fetch-model.sh
  if [ "$platform" = "windows" ]; then
    sidecar="$(mktemp -d)"
    mv "$models_dir"/*.gguf "$sidecar"/
  fi
else
  rm -f "$models_dir"/*.gguf
fi

# 3. Build the Tauri bundle (compiles the embedded Rust core + installers).
#    CI passes unset signing secrets as empty strings, and Tauri treats an empty
#    APPLE_CERTIFICATE as a certificate to import. Drop empty values so runs
#    without signing material (pull requests, forks) build unsigned installers.
for var in TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD APPLE_CERTIFICATE \
  APPLE_CERTIFICATE_PASSWORD APPLE_SIGNING_IDENTITY APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID; do
  if [ -z "${!var:-}" ]; then unset "$var"; fi
done

# 4. Per-build overrides (version, unsigned updater, Windows signing, updater
#    channel) from the environment; see ci/desktop/tauri-overrides.mjs.
if [ -n "${HEARTH_WIN_SIGN_MODE:-}" ] && [ -z "${HEARTH_WIN_SIGN_SCRIPT:-}" ]; then
  HEARTH_WIN_SIGN_SCRIPT="$(pwd)/ci/desktop/windows-sign.ps1"
  if command -v cygpath >/dev/null 2>&1; then
    HEARTH_WIN_SIGN_SCRIPT="$(cygpath -w "$HEARTH_WIN_SIGN_SCRIPT")"
  fi
  export HEARTH_WIN_SIGN_SCRIPT
fi
if [ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  echo "TAURI_SIGNING_PRIVATE_KEY not set: building without updater artifacts (unsigned)"
fi
mkdir -p apps/desktop/src-tauri/target
overrides="apps/desktop/src-tauri/target/build-overrides.conf.json"
node ci/desktop/tauri-overrides.mjs > "$overrides"
build_args=()
if [ "$(cat "$overrides")" != "{}" ]; then
  echo "Tauri overrides: $(cat "$overrides")"
  build_args+=(--config src-tauri/target/build-overrides.conf.json)
fi
# The test channel adds the webdriver feature so the Windows e2e job can drive the app
# (apps/desktop/src-tauri/src/window.rs). It never reaches a beta or stable build.
if [ "${HEARTH_UPDATE_CHANNEL:-stable}" = "test" ]; then
  build_args+=(--features webdriver)
fi
pnpm --filter @hearth/desktop exec tauri build ${build_args[@]+"${build_args[@]}"}

# 5. Collect installers, Tauri updater signatures (.sig) and checksums into dist/.
mkdir -p dist
bundle="apps/desktop/src-tauri/target/release/bundle"
if [ -d "$bundle" ]; then
  find "$bundle" -type f \
    \( -name '*.msi' -o -name '*.exe' -o -name '*.dmg' \
       -o -name '*.AppImage' -o -name '*.deb' -o -name '*.app.tar.gz' -o -name '*.sig' \) \
    -exec cp {} dist/ \;
fi

# Always leave a manifest so the platform has at least one artifact to sign.
echo "hearth ${platform} ${GITHUB_SHA:-${CI_COMMIT_SHA:-local}}" > "dist/hearth-${platform}.txt"
(cd dist && for f in *; do
  case "$f" in *.sha256 | *.sig) continue ;; esac
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$f" > "$f.sha256"
  else
    shasum -a 256 "$f" > "$f.sha256"
  fi
done)

echo "Staged desktop artifacts for ${platform}:"
ls -1 dist

# 6. Windows: the verified model and its lock, delivered beside the installer.
if [ -n "$sidecar" ]; then
  mkdir -p dist/models
  mv "$sidecar"/*.gguf dist/models/
  cp "$models_dir/models.lock" "$models_dir"/LICENSE-*.txt dist/models/
  rmdir "$sidecar"
fi
