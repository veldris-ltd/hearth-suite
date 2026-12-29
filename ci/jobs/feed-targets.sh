#!/usr/bin/env bash
# Fetch the targets.json that CI kept when it last published or renewed a channel (P15.3).
#   feed-targets.sh <beta|stable> <out-dir>
#   GH_TOKEN   token with actions: read
# Only this repository's own runs count, not those of forks; the targets signature is checked
# before anything is signed over it.
# shellcheck source=ci/lib.sh
source "$(dirname "$0")/../lib.sh"
cd "$CI_ROOT" || exit 1
channel="${1:?usage: feed-targets.sh <beta|stable> <out-dir>}"
out="${2:?usage: feed-targets.sh <beta|stable> <out-dir>}"
ci_need gh unzip
repo="repos/${GITHUB_REPOSITORY:?}"
id="$(gh api "$repo/actions/artifacts?name=feed-targets-$channel&per_page=100" --jq '
  [.artifacts[] | select(.expired | not)
    | select(.workflow_run.head_repository_id == .workflow_run.repository_id)]
  | max_by(.created_at) | .id // empty')"
[ -n "$id" ] || { ci_error "no kept targets.json for $channel: publish a release on it first"; exit 1; }
mkdir -p "$out"
zip="$(ci_tmp)/feed-targets.zip"
gh api "$repo/actions/artifacts/$id/zip" > "$zip"
unzip -oq "$zip" targets.json -d "$out"
rm -f "$zip"
