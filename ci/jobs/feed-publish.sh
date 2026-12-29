#!/usr/bin/env bash
# Publish a channel's update feed over SSH, or refresh its short-lived signatures
# (P12.2, P15.3, AC-WIN-4, AC-REL-5, ADR-HS-010). The feed is static files in
# FEED_PATH, served as <HEARTH_UPDATE_URL>/<channel>/:
#   N.root.json, targets.json      signed before this script runs
#   snapshot.json, timestamp.json  signed here; they last 7 days and 1 day
#   latest.json                    Tauri updater manifest
#   <installers>                   with their Tauri .sig and .sha256
#
#   feed-publish.sh publish <dir> <beta|stable>   <dir> holds the whole release
#   feed-publish.sh refresh <dir> <beta|stable>   <dir> holds targets.json only, taken from CI
#                                                 and never from the feed host: a host that was
#                                                 broken into must not get old files signed again
#
#   HEARTH_SNAPSHOT_SEED, HEARTH_TIMESTAMP_SEED   base64 role seeds
#   FEED_HOST          feed host (the Plesk server hostname)
#   FEED_USER          SSH user of the feed subscription
#   FEED_PATH          the channel's own directory there; "." when the key is pinned to it
#   FEED_PORT          SSH port (default 22)
#   FEED_SSH_KEY       private key authorised for that user
#   FEED_KNOWN_HOSTS   the host's public key line(s), pinned
# shellcheck source=ci/lib.sh
source "$(dirname "$0")/../lib.sh"
cd "$CI_ROOT" || exit 1

usage="usage: feed-publish.sh <publish|refresh> <dir> <beta|stable>"
mode="${1:?$usage}"
dir="${2:?$usage}"
channel="${3:?$usage}"
case "$mode" in publish | refresh) ;; *) ci_error "$usage"; exit 2 ;; esac
case "$channel" in beta | stable) ;; *) ci_error "$usage"; exit 2 ;; esac
for var in FEED_HOST FEED_USER FEED_SSH_KEY FEED_KNOWN_HOSTS HEARTH_SNAPSHOT_SEED HEARTH_TIMESTAMP_SEED; do
  [ -n "${!var:-}" ] || { ci_error "$var is not set"; exit 1; }
done
needed=(targets.json)
if [ "$mode" = publish ]; then needed+=(latest.json); fi
for f in "${needed[@]}"; do
  [ -f "$dir/$f" ] || { ci_error "$dir/$f missing"; exit 1; }
done
roots="$(ci_tuf_roots "$channel")"
ci_need rsync ssh

# Sign the online roles, then run the client's whole check on the result. Both start from the
# pins of the committed root, which generate-metadata.sh held against those in the app.
cp "$roots"/*.root.json "$dir/"
ci_tuf_pin "$roots/1.root.json"
ci_tuf online --dir "$dir"
version="$(ci_tuf verify --dir "$dir")"

key="$(ci_secret_file FEED_SSH_KEY)"
known_hosts="$(ci_secret_file FEED_KNOWN_HOSTS)"
trap 'rm -rf "$(ci_tmp)/secrets"' EXIT
remote="${FEED_USER}@${FEED_HOST}:${FEED_PATH:-.}/"
ssh_cmd="ssh -p ${FEED_PORT:-22} -i $key -o IdentitiesOnly=yes -o UserKnownHostsFile=$known_hosts -o StrictHostKeyChecking=yes"
send() { rsync -rlptz --chmod=D755,F644 -e "$ssh_cmd" "$@" "$remote"; }
installers=(--include='*.msi' --include='*.exe' --include='*.AppImage' --include='*.deb'
  --include='*.app.tar.gz' --include='*.sig' --include='*.sha256' --exclude='*')

# Installers go first, so that a client never reads about a file that is not there yet; then the
# metadata, swapped in together at the end of its transfer.
if [ "$mode" = publish ]; then send "${installers[@]}" "$dir/"; fi
metadata=("$dir"/*.root.json "$dir/targets.json" "$dir/snapshot.json" "$dir/timestamp.json")
if [ "$mode" = publish ]; then metadata+=("$dir/latest.json"); fi
# --checksum: by size and date alone, rsync would skip a file changed within the same second, or
# one that somebody altered on the host.
send --checksum --delay-updates "${metadata[@]}"
# Last, drop the previous release's installers. The filter protects everything else there.
if [ "$mode" = publish ]; then send --delete "${installers[@]}" "$dir/"; fi
echo "$mode: the $channel feed offers version $version"
