#!/usr/bin/env bash
set -euo pipefail

# Download the APK that Google Play makes from an uploaded bundle, for the release on GitHub.
# It runs on every CPU type in the bundle, and is signed with the same key as Robrix on Google Play.
# See packaging/google-play.md for the one-time setup.
#
# Usage: ./packaging/download-google-play-apk.sh VERSION_CODE path/to/robrix.apk
#
# Config (env vars; the release.yml `for_google_play_apk` job supplies these):
#   GOOGLE_PLAY_ACCESS_TOKEN  access token for the Google Play Developer API (required)

VERSION_CODE="${1:?pass the version code of the bundle}"
APK="${2:?pass the path to save the APK to}"
: "${GOOGLE_PLAY_ACCESS_TOKEN:?set GOOGLE_PLAY_ACCESS_TOKEN}"

# Requests something about the bundle's APKs.
play () {  # path under them, more curl arguments
    local path="$1"
    shift
    curl --silent --show-error --header "Authorization: Bearer $GOOGLE_PLAY_ACCESS_TOKEN" "$@" \
      "https://androidpublisher.googleapis.com/androidpublisher/v3/applications/rs.robius.robrix/generatedApks/$VERSION_CODE$path"
}

# Google makes the APKs after the upload, and answers with a 404 error until it's done.
echo "==> Waiting for Google Play's APK of version code $VERSION_CODE..."
ID=""
while [[ -z "$ID" ]]; do
    if (( SECONDS > 1800 )); then
        echo "Error: Google Play still has no APK of version code $VERSION_CODE after 30 minutes." >&2
        exit 1
    fi
    RESPONSE=$(play "" --max-time 60 --write-out '\n%{http_code}') || RESPONSE=$'\n000'
    STATUS="${RESPONSE##*$'\n'}"
    RESPONSE="${RESPONSE%$'\n'*}"
    case "$STATUS" in
        200) ID=$(jq -r '[.generatedApks[]?.generatedUniversalApk.downloadId // empty][0] // empty | @uri' <<< "$RESPONSE") ;;
        404 | 429 | 5?? | 000) ;;
        *)
            jq -r '"Error from Google: \(.error.message)"' <<< "$RESPONSE" >&2 2>/dev/null || echo "$RESPONSE" >&2
            exit 1
            ;;
    esac
    [[ -n "$ID" ]] || sleep 15
done

play "/downloads/$ID:download?alt=media" --fail --location --retry 5 --max-time 900 --output "$APK"
unzip -tq "$APK"
ls -lh "$APK"
echo "==> Downloaded $APK"
