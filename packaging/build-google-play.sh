#!/usr/bin/env bash
set -euo pipefail

# Build and sign Robrix's Android App Bundle (.aab) for Google Play, then
# optionally upload it to one of the app's tracks.
# See packaging/google-play.md for the one-time setup.
#
# Config (env vars; the release.yml `for_google_play` job supplies these):
#   ANDROID_UPLOAD_KEYSTORE           path to the keystore with the upload key (required)
#   ANDROID_UPLOAD_KEYSTORE_PASSWORD  the keystore's password (required)
#   ANDROID_UPLOAD_KEY_ALIAS          the upload key's alias (default: the one in the `.makepad`
#                                     file next to the keystore, or else "upload")
#   ANDROID_VERSION_CODE              version code (default: the one Cargo.toml sets)
#   GOOGLE_PLAY_TRACK                 track to upload to, e.g. "internal" (default: don't upload)
#   GOOGLE_PLAY_SERVICE_ACCOUNT       path to the service account's JSON key (required to upload)
#   ROBRIX_PUSH_GATEWAY               the push gateway's URL (see packaging/push-notifications.md)
#
# Needs cargo-makepad, with its Android toolchain:
#   cargo makepad android --abi=aarch64,armv7 install-toolchain --full-ndk

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

KEYSTORE="${ANDROID_UPLOAD_KEYSTORE:?set ANDROID_UPLOAD_KEYSTORE to the path of the upload keystore}"
: "${ANDROID_UPLOAD_KEYSTORE_PASSWORD:?set ANDROID_UPLOAD_KEYSTORE_PASSWORD}"
TRACK="${GOOGLE_PLAY_TRACK:-}"
# Checked before the long build rather than after it.
if [[ ! -s "$KEYSTORE" ]]; then
    echo "Error: no keystore at $KEYSTORE." >&2
    exit 1
fi
if [[ -n "$TRACK" && ! -s "${GOOGLE_PLAY_SERVICE_ACCOUNT:-}" ]]; then
    echo "Error: set GOOGLE_PLAY_SERVICE_ACCOUNT to the service account's JSON key to upload." >&2
    exit 1
fi

cd "$REPO_ROOT"
PACKAGE="rs.robius.robrix"
VERSION=$(cargo metadata --no-deps --format-version 1 \
  | jq -r '.packages[] | select(.name=="robrix") | .version')

# ---- 1. Build and sign ----
KEY_ALIAS_ARG=()
# cargo-makepad reads the `.makepad` file itself.
if [[ -n "${ANDROID_UPLOAD_KEY_ALIAS:-}" || ! -e "$KEYSTORE.makepad" ]]; then
    KEY_ALIAS_ARG=("--keystore-key-alias=${ANDROID_UPLOAD_KEY_ALIAS:-upload}")
fi
VERSION_CODE_ARG=()
if [[ -n "${ANDROID_VERSION_CODE:-}" ]]; then
    VERSION_CODE_ARG=("--version-code=$ANDROID_VERSION_CODE")
fi
AWS_LC_SYS_CMAKE_BUILDER=1 \
CARGO_PROFILE_RELEASE_DEBUG=false \
CARGO_PROFILE_RELEASE_STRIP=symbols \
CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
CARGO_PROFILE_RELEASE_LTO=fat \
MAKEPAD_KEYSTORE_PASS="$ANDROID_UPLOAD_KEYSTORE_PASSWORD" \
cargo makepad android --abi=aarch64,armv7 \
  --keystore="$KEYSTORE" \
  ${KEY_ALIAS_ARG[@]+"${KEY_ALIAS_ARG[@]}"} \
  ${VERSION_CODE_ARG[@]+"${VERSION_CODE_ARG[@]}"} \
  build-aab -p robrix --release

AAB="$REPO_ROOT/target/android/makepad-android-aab/robrix/robrix-${VERSION}-android.aab"
mv "$(dirname "$AAB")/robrix.aab" "$AAB"
ls -lh "$AAB"
echo "==> Packaged $AAB"

# ---- 2. Upload to Google Play (optional) ----
if [[ -z "$TRACK" ]]; then
    echo "==> Skipping the Google Play upload (GOOGLE_PLAY_TRACK isn't set)."
    exit 0
fi

base64url () { openssl base64 -A | tr '+/' '-_' | tr -d '='; }

# Sends a request and prints the response, or Google's error message if it fails.
send () {
    local response
    if ! response=$(curl --silent --show-error --fail-with-body --max-time 900 "$@"); then
        jq -r '"Error from Google: \(.error_description // .error.message)"' <<< "$response" >&2 2>/dev/null \
          || echo "$response" >&2
        return 1
    fi
    printf '%s' "$response"
}

echo "==> Logging in to the Google Play Developer API..."
NOW=$(date +%s)
HEADER='{"alg":"RS256","typ":"JWT"}'
CLAIMS=$(jq -c --argjson now "$NOW" '{
    iss: .client_email,
    scope: "https://www.googleapis.com/auth/androidpublisher",
    aud: "https://oauth2.googleapis.com/token",
    iat: $now,
    exp: ($now + 3600)
  }' "$GOOGLE_PLAY_SERVICE_ACCOUNT")
UNSIGNED="$(printf '%s' "$HEADER" | base64url).$(printf '%s' "$CLAIMS" | base64url)"
SIGNATURE=$(printf '%s' "$UNSIGNED" \
  | openssl dgst -sha256 -sign <(jq -r .private_key "$GOOGLE_PLAY_SERVICE_ACCOUNT") -binary \
  | base64url)
TOKEN=$(send https://oauth2.googleapis.com/token \
    --data-urlencode 'grant_type=urn:ietf:params:oauth:grant-type:jwt-bearer' \
    --data-urlencode "assertion=$UNSIGNED.$SIGNATURE" \
  | jq -r .access_token)

play () {  # method, path under the app, more curl arguments
    local method="$1" path="$2"
    shift 2
    send --request "$method" --header "Authorization: Bearer $TOKEN" "$@" \
      "https://androidpublisher.googleapis.com/${UPLOAD:-}androidpublisher/v3/applications/$PACKAGE/$path"
}

EDIT=$(play POST edits --header 'Content-Length: 0' | jq -r .id)

echo "==> Uploading $(basename "$AAB")..."
VERSION_CODE=$(UPLOAD=upload/ play POST "edits/$EDIT/bundles?uploadType=media" \
    --header 'Content-Type: application/octet-stream' \
    --data-binary "@$AAB" \
  | jq -r .versionCode)

# Makes the bundle the track's release, and publishes the edit.
release () {  # status
    local body
    body=$(jq -n --arg track "$TRACK" --arg code "$VERSION_CODE" --arg status "$1" \
      '{track: $track, releases: [{versionCodes: [$code], status: $status}]}')
    play PUT "edits/$EDIT/tracks/$TRACK" --header 'Content-Type: application/json' --data "$body" \
      && play POST "edits/$EDIT:commit" --header 'Content-Length: 0'
}

if result=$(release completed 2>&1); then
    echo "==> Released version code $VERSION_CODE to the $TRACK track."
elif [[ "$result" == *"draft app"* ]]; then
    # Google only takes draft releases until the app is published for the first time.
    release draft > /dev/null
    echo "==> Uploaded version code $VERSION_CODE to the $TRACK track as a draft."
    echo "    Roll it out in the Play Console."
else
    echo "$result" >&2
    exit 1
fi
