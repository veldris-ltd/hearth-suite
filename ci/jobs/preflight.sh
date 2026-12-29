#!/usr/bin/env bash
# Release preflight for one publish target (P15.1, AC-CI-8); see ci/preflight.mjs. Checks only where
# publishing happens, on main and on version tags: other refs cannot read the publish environments.
#   preflight.sh <oss|website|beta|stable-signing|stable>
# shellcheck source=ci/lib.sh
source "$(dirname "$0")/../lib.sh"
cd "$CI_ROOT" || exit 1
target="${1:?usage: preflight.sh <target>}"
if ! ci_is_main_push && [ "${GITHUB_REF_TYPE:-}" != "tag" ] && [ -z "${CI_COMMIT_TAG:-}" ]; then
  ci_notice "not main or a version tag: nothing is published, so $target is not checked"
  exit 0
fi
node ci/preflight.mjs "$target"
