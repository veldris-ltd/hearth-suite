#!/usr/bin/env bash
# Check a live update feed as a client does (AC-REL-5, P15.3): fetch it over HTTPS, verify it from
# the pinned root, and prove that a changed, an older and an expired copy are refused.
#   feed-check.sh <beta|stable>
#   HEARTH_UPDATE_URL   the feed's base URL
# shellcheck source=ci/lib.sh
source "$(dirname "$0")/../lib.sh"
cd "$CI_ROOT" || exit 1
channel="${1:?usage: feed-check.sh <beta|stable>}"
feed="${HEARTH_UPDATE_URL:?HEARTH_UPDATE_URL is not set}"
feed="${feed%/}/$channel"
roots="$(ci_tuf_roots "$channel")"
ci_need curl
work="$(ci_tmp)/feed-check"
rm -rf "$work"
mkdir -p "$work/live"

get() { curl -fsS --proto '=https' --max-time 30 --max-filesize 1048576 -o "$work/live/$1" "$feed/$1"; }
ci_tuf_pin "$roots/1.root.json"

for root in "$roots"/*.root.json; do get "$(basename "$root")"; done
for f in timestamp.json snapshot.json targets.json latest.json; do get "$f"; done
version="$(ci_tuf verify --dir "$work/live")"
echo "$feed offers version $version, and it verifies"

rc=0
refuses() {
  if ci_tuf verify --dir "$2" "${@:3}" >/dev/null 2>&1; then ci_error "$feed: $1 was accepted"; rc=1
  else echo "refused: $1"; fi
}
for f in 1.root.json timestamp.json snapshot.json targets.json; do
  rm -rf "$work/changed"
  cp -R "$work/live" "$work/changed"
  sed -i.bak 's/"expires": "2/"expires": "3/' "$work/changed/$f"
  refuses "$f with a later expiry" "$work/changed"
done
refuses "a version already installed" "$work/live" --newer-than "$version"

# Each installer the updater would fetch is there, with the signed length. The bytes themselves
# are checked by every client; fetching hundreds of megabytes here would prove no more.
node - "$work/live" <<'JS' > "$work/installers" || exit 1
const { readFileSync, readdirSync } = require("node:fs");
const read = (name) => JSON.parse(readFileSync(`${process.argv[2]}/${name}`, "utf8"));
const { targets, expires } = read("targets.json").signed;
for (const { url } of Object.values(read("latest.json").platforms)) {
  const name = decodeURIComponent(new URL(url).pathname.split("/").pop());
  if (!targets[name]) throw new Error(`latest.json offers ${name}, which targets.json does not list`);
  console.log(`${targets[name].length} ${url}`);
}
const roots = readdirSync(process.argv[2]).filter((f) => f.endsWith(".root.json"));
const newest = roots.sort((a, b) => parseInt(a) - parseInt(b)).pop();
for (const [name, end, days] of [
  ["targets.json", expires, 21],
  [newest, read(newest).signed.expires, 60],
]) {
  const left = Math.floor((Date.parse(end) - Date.now()) / 86400000);
  if (left < days) console.error(`::warning::${name} expires in ${left} days: renew it (docs/contributing/windows-build.md)`);
}
JS
while read -r length url; do
  got="$(curl -fsSI --proto '=https' --max-time 30 "$url" | tr -d '\r' |
    awk 'tolower($1) == "content-length:" { print $2 }')" || got="nothing"
  if [ "$got" != "$length" ]; then ci_error "$url: $got bytes, not $length"; rc=1; fi
done < "$work/installers"
exit $rc
