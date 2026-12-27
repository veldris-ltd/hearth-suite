#!/usr/bin/env bash
# EV-7, zero egress: Ember gives the same output with and without a network,
# and makes no network connection attempts (P13.2, AC-AI-1, X-SEC).
#
# Runs the eval binary's fixed reference request three ways:
#   1. normally;
#   2. in a fresh network namespace with no interfaces up (`unshare -rn`),
#      the Linux equivalent of a disabled adapter;
#   3. normally, under strace, counting connect() calls to IPv4/IPv6 addresses.
# The Windows variant (adapter disabled, then deny-all firewall) is a step in
# docs/testing/windows-test-programme.md.
#
# Usage: ev7.sh <evals-binary> <models-dir>
set -euo pipefail
bin="${1:?usage: ev7.sh <evals-binary> <models-dir>}"
models="${2:?usage: ev7.sh <evals-binary> <models-dir>}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

reference() { "$@" "$bin" "$models" --only EV-7-reference 2>/dev/null | sed -E 's/first_token=[0-9]+ms total=[0-9]+ms //'; }

reference env > "$work/online.txt"
reference unshare -rn > "$work/offline.txt"
strace -f -qq -e trace=connect -o "$work/strace.txt" "$bin" "$models" --only EV-7-reference >/dev/null 2>&1
inet=$(grep -cE 'connect\(.*AF_INET6?' "$work/strace.txt" || true)

echo "online:  $(cat "$work/online.txt")"
echo "offline: $(cat "$work/offline.txt")"
echo "IPv4/IPv6 connect() attempts: $inet"
if ! cmp -s "$work/online.txt" "$work/offline.txt"; then
  echo "EV-7 FAIL: output differs without a network"; exit 1
fi
if [ "$inet" -ne 0 ]; then
  echo "EV-7 FAIL: network connection attempts"; grep -E 'AF_INET' "$work/strace.txt"; exit 1
fi
echo "EV-7 PASS"
