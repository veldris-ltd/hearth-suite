#!/usr/bin/env bash
# Pack a .deb again so that it does not depend on when it was built (AC-CI-9): Tauri writes the time
# of the build into every entry. The contents stay as they are.
#   SOURCE_DATE_EPOCH=<seconds> normalise-deb.sh <file.deb>
set -euo pipefail
deb="${1:?usage: normalise-deb.sh <file.deb>}"
: "${SOURCE_DATE_EPOCH:?SOURCE_DATE_EPOCH is not set}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
(umask 022 && dpkg-deb -R "$deb" "$work/root")
chmod 755 "$work/root"
find "$work/root" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
# gzip, as Tauri uses: Debian 11 and older cannot read Ubuntu's default.
dpkg-deb --root-owner-group -Zgzip -b "$work/root" "$work/out.deb" >/dev/null
cat "$work/out.deb" > "$deb"
