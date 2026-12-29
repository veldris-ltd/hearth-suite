#!/usr/bin/env bash
# Reproducible core library (AC-CI-4, AC-CI-9): build it from two copies of the commit in
# differently named directories and compare. The installers are rebuilt by ci/desktop/rebuild.sh.
# shellcheck source=ci/lib.sh
source "$(dirname "$0")/../lib.sh"
cd "$CI_ROOT" || exit 1
work="$(ci_tmp)/reproducible"
rm -rf "$work"
libraries=(libhearth_ffi.so libhearth_ffi.a libhearth_ffi.dylib hearth_ffi.dll)
for copy in a "another/directory/b"; do
  mkdir -p "$work/$copy"
  git archive HEAD | tar -x -C "$work/$copy"
  SOURCE_DATE_EPOCH="$(git log -1 --format=%ct)"
  export SOURCE_DATE_EPOCH
  (
    cd "$work/$copy"
    source ci/desktop/reproducible-env.sh
    cargo build --release --locked -p hearth-ffi
    cd target/release
    shopt -s nullglob
    built=()
    for lib in "${libraries[@]}"; do if [ -f "$lib" ]; then built+=("$lib"); fi; done
    [ ${#built[@]} -gt 0 ] || { ci_error "no shipped library was built"; exit 1; }
    sha256sum "${built[@]}"
  ) | tee "$work/$(basename "$copy").sha256"
  rm -rf "${work:?}/$copy/target"
done
cmp "$work/a.sha256" "$work/b.sha256" || { ci_error "reproducible build check failed: output hashes differ"; exit 1; }
echo "Reproducible build verified."
