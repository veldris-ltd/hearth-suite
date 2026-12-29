# shellcheck shell=bash
# Sourced by every script that builds something we ship, so that anyone who builds the same commit
# gets the same bytes (P15.4, AC-CI-4, AC-CI-9). Run it from the repository root. What differs
# between two machines, and what removes it:
#   the time        SOURCE_DATE_EPOCH, the commit's own date
#   the directory   compilers write paths into panic messages and assertions: map them to fixed ones
#   the linker      Microsoft's writes a time and a random id unless given /Brepro
# One thing is left: Cargo puts the absolute path of crates/ into the desktop app's symbol names,
# because they are outside its workspace. Two builds of the app match only at the same path.
#   incremental     off: it splits code differently from one build to the next

SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)}"
export SOURCE_DATE_EPOCH CARGO_INCREMENTAL=0 TZ=UTC LC_ALL=C.UTF-8

hearth_repro_flags() {
  local root home sep=$'\x1f' flags
  root="$(pwd -P)"
  home="${CARGO_HOME:-$HOME/.cargo}"
  if command -v cygpath >/dev/null 2>&1; then
    root="$(cygpath -w "$root")"
    home="$(cygpath -w "$home")"
  else
    # C sources (SQLite and others). Microsoft's compiler has no such switch.
    local map="-ffile-prefix-map=$root=/hearth -ffile-prefix-map=$home=/cargo"
    export CFLAGS="${CFLAGS:-} $map" CXXFLAGS="${CXXFLAGS:-} $map"
  fi
  flags="--remap-path-prefix=$root=/hearth${sep}--remap-path-prefix=$home=/cargo"
  if command -v cygpath >/dev/null 2>&1; then flags+="${sep}-Clink-arg=/Brepro"; fi
  # Unlike RUSTFLAGS, this form allows spaces in a path. It replaces RUSTFLAGS.
  export CARGO_ENCODED_RUSTFLAGS="$flags"
}
hearth_repro_flags
