#!/usr/bin/env bash
set -euo pipefail

# Upload Robrix's Android App Bundle (.aab), and release it to one of the app's tracks on Google Play.
# See packaging/google-play.md for the one-time setup.
#
# Usage: ./packaging/upload-google-play.sh path/to/bundle.aab
#
# Config (env vars; the release.yml `for_google_play` job supplies these):
#   GOOGLE_PLAY_TRACK         track to release to, e.g. "internal" (required)
#   GOOGLE_PLAY_ACCESS_TOKEN  access token for the Google Play Developer API (required)

AAB="${1:?pass the path to the bundle}"
TRACK="${GOOGLE_PLAY_TRACK:?set GOOGLE_PLAY_TRACK to the track to release to}"
: "${GOOGLE_PLAY_ACCESS_TOKEN:?set GOOGLE_PLAY_ACCESS_TOKEN}"
if [[ ! -s "$AAB" ]]; then
    echo "Error: no bundle at $AAB." >&2
    exit 1
fi
PACKAGE="rs.robius.robrix"

# "What's new" on Google Play is the introduction of our release notes: everything above their first
# heading, without the Markdown. It can only have 500 characters, so this leaves out the paragraphs
# at its end that don't fit.
REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION=$(cargo metadata --no-deps --format-version 1 --manifest-path "$REPO_ROOT/Cargo.toml" \
  | jq -r '.packages[] | select(.name=="robrix") | .version')
RELEASE_NOTES="$REPO_ROOT/docs/RELEASE_NOTES_v$VERSION.md"
WHATS_NEW=""
if [[ -s "$RELEASE_NOTES" ]]; then
    WHATS_NEW=$(jq --raw-input --slurp --raw-output --arg version "$VERSION" '
        gsub("\r"; "") | gsub("@VERSION@"; $version)
        | "\n" + . | split("\n#")[0]
        | gsub("\\[(?<text>[^\\]]*)\\]\\([^)]*\\)"; .text) | gsub("\\*\\*|`"; "")
        | split("\n\n") | map(ltrimstr("\n") | rtrimstr("\n") | select(. != "")) as $paragraphs
        | [range($paragraphs | length; 0; -1) as $count | $paragraphs[:$count] | join("\n\n")
            | select(length <= 500)][0] // ""
    ' "$RELEASE_NOTES")
fi
WHATS_NEW="${WHATS_NEW:-The list of changes is at https://github.com/project-robius/robrix/releases}"
echo "==> What's new: $WHATS_NEW"

# Sends a request and prints the response, or Google's error message if it fails.
play () {  # method, path under the app, more curl arguments
    local method="$1" path="$2" response
    shift 2
    if ! response=$(curl --silent --show-error --fail-with-body --max-time 900 --request "$method" \
        --header "Authorization: Bearer $GOOGLE_PLAY_ACCESS_TOKEN" "$@" \
        "https://androidpublisher.googleapis.com/${UPLOAD:-}androidpublisher/v3/applications/$PACKAGE/$path"); then
        jq -r '"Error from Google: \(.error.message)"' <<< "$response" >&2 2>/dev/null \
          || echo "$response" >&2
        return 1
    fi
    printf '%s' "$response"
}

EDIT=$(play POST edits --header 'Content-Length: 0' | jq -r .id)

echo "==> Uploading $(basename "$AAB")..."
VERSION_CODE=$(UPLOAD=upload/ play POST "edits/$EDIT/bundles?uploadType=media" \
    --header 'Content-Type: application/octet-stream' \
    --data-binary "@$AAB" \
  | jq -r .versionCode)

# Makes the bundle the track's release, and publishes the edit.
# If Google is still reviewing earlier changes, that fails: by default, it'd cancel their review.
release () {  # status
    local body
    body=$(jq -n --arg track "$TRACK" --arg code "$VERSION_CODE" --arg status "$1" \
      --arg whats_new "$WHATS_NEW" \
      '{track: $track, releases: [{versionCodes: [$code], status: $status,
        releaseNotes: [{language: "en-US", text: $whats_new}]}]}')
    play PUT "edits/$EDIT/tracks/$TRACK" --header 'Content-Type: application/json' --data "$body" > /dev/null \
      && play POST "edits/$EDIT:commit?changesInReviewBehavior=ERROR_IF_IN_REVIEW" \
        --header 'Content-Length: 0' > /dev/null
}

if result=$(release completed 2>&1); then
    echo "==> Released version code $VERSION_CODE to the $TRACK track."
elif [[ "$result" == *"draft app"* ]]; then
    # Google only takes draft releases until the app is published for the first time.
    release draft
    echo "==> Uploaded version code $VERSION_CODE to the $TRACK track as a draft."
    echo "    Roll it out in the Play Console."
else
    echo "$result" >&2
    exit 1
fi
