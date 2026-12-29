#!/usr/bin/env bash
# Publish the GitHub Release of a version tag (P15.5, AC-LAUNCH-8).
#   github-release.sh <signed-release-dir>
#   GH_TOKEN   the job's token, with contents: write
#
# The release is filled as a draft that nobody sees. Only when GitHub holds exactly the files that
# were signed, by SHA-256, is it published; with immutable releases on, it can then never change.
# Safe to run again: it continues a draft, and only checks a published release.
# shellcheck source=ci/lib.sh
source "$(dirname "$0")/../lib.sh"
cd "$CI_ROOT" || exit 1
dir="$(cd "${1:?usage: github-release.sh <signed-release-dir>}" && pwd)"
ci_need gh node
repo="${GITHUB_REPOSITORY:?}"
tag="${GITHUB_REF_NAME:?}"
[ "${GITHUB_REF_TYPE:-}" = "tag" ] || { ci_error "a release needs a version tag"; exit 1; }
version="$(node scripts/version.mjs build)" # fails unless the tag is this commit's version

list="$(node scripts/release-assets.mjs list --dir "$dir" --version "$version")"
node scripts/releases.mjs manifest --dir "$dir" --version "$version" \
  --base-url "https://github.com/$repo/releases/download/$tag/" --out "$dir/releases.json"
files=("$dir/releases.json")
while IFS= read -r file; do files+=("$dir/$file"); done <<<"$list"

# A draft cannot be found by its tag, so look through the list: "<id> <is it a draft>".
find_release() {
  gh api "repos/$repo/releases?per_page=100" \
    --jq "map(select(.tag_name == \"$tag\"))[0] // empty | \"\(.id) \(.draft)\""
}
found="$(find_release)"
if [ -z "$found" ]; then
  notes="$(ci_tmp)/release-notes.md"
  {
    node scripts/release-notes.mjs "$version"
    cat <<NOTES

## Check your download

Each file has a checksum (\`.sha256\`), a Sigstore signature (\`.cosign.sig\` and \`.cosign.pem\`) and
most have an SBOM (\`.cdx.json\`). GitHub also attests where the installers were built:

\`\`\`
gh attestation verify <file> --repo $repo
\`\`\`

To build the Linux installers yourself and get the same files, see
[Reproducible builds](https://github.com/$repo/blob/$tag/docs/contributing/reproducible-builds.md).
NOTES
  } > "$notes"
  gh api -X POST "repos/$repo/releases" -f tag_name="$tag" -f name="Hearth Suite $version" \
    -F body="@$notes" -F draft=true --silent
  found="$(find_release)"
fi
read -r id draft <<<"$found"
if [ "$draft" = "true" ]; then
  # Uploads from an earlier attempt are replaced.
  gh release upload "$tag" "${files[@]}" --clobber --repo "$repo"
fi

assets="$(ci_tmp)/release-assets.json"
gh api --paginate --slurp "repos/$repo/releases/$id/assets?per_page=100" |
  node -e 'console.log(JSON.stringify(JSON.parse(require("fs").readFileSync(0, "utf8")).flat()))' > "$assets"
node scripts/release-assets.mjs compare --dir "$dir" --version "$version" --assets "$assets"
if [ "$draft" = "true" ]; then
  gh api -X PATCH "repos/$repo/releases/$id" -F draft=false -f make_latest=true --silent
fi
# As a visitor would: every link in releases.json works and every download has its hash.
node scripts/releases.mjs check "$dir/releases.json"
echo "Published https://github.com/$repo/releases/tag/$tag"
