#!/usr/bin/env bash
# Dependency review for pull and merge requests (P13.5): every lockfile change
# against the target branch, in the job summary; fails when a new package comes
# from outside its registry. See scripts/dependency-review.mjs.
#
# Base: DEPENDENCY_REVIEW_BASE, else GitLab's merge request diff base, else
# GitHub's pull request base branch (fetched here; checkouts are shallow).
# shellcheck source=ci/lib.sh
source "$(dirname "$0")/../lib.sh"
cd "$CI_ROOT" || exit 1
ci_pnpm_install

base="${DEPENDENCY_REVIEW_BASE:-${CI_MERGE_REQUEST_DIFF_BASE_SHA:-}}"
if [ -z "$base" ] && [ -n "${GITHUB_BASE_REF:-}" ]; then
  git fetch --no-tags --depth=1 origin "$GITHUB_BASE_REF"
  base="$(git rev-parse FETCH_HEAD)"
fi
if [ -z "$base" ]; then
  ci_notice "dependency review: no pull or merge request base; nothing to compare"
  exit 0
fi
if ! git cat-file -e "$base^{commit}" 2>/dev/null; then
  git fetch --no-tags --depth=1 origin "$base"
fi

ci_group "dependency review against ${base:0:12}"
node scripts/dependency-review.mjs --base "$base" ${GITHUB_STEP_SUMMARY:+--summary "$GITHUB_STEP_SUMMARY"}
ci_endgroup
