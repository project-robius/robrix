#!/usr/bin/env bash
set -euo pipefail

# Build and sign Robrix's Android App Bundle (.aab) for Google Play.
# See packaging/google-play.md for the one-time setup, and upload-google-play.sh to upload it.
#
# Config (env vars; the release.yml `for_google_play` job supplies these):
#   ANDROID_UPLOAD_KEYSTORE           path to the keystore with the upload key (required)
#   ANDROID_UPLOAD_KEYSTORE_PASSWORD  the keystore's password (required)
#   ANDROID_UPLOAD_KEY_ALIAS          the upload key's alias (default: the one in the `.makepad`
#                                     file next to the keystore, or else "upload")
#   ANDROID_VERSION_CODE              version code (default: the one Cargo.toml sets)
#   ROBRIX_PUSH_GATEWAY               the push gateway's URL (see packaging/push-notifications.md)
#
# Needs cargo-makepad, with its Android toolchain:
#   cargo makepad android --abi=aarch64,armv7 install-toolchain --full-ndk

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

KEYSTORE="${ANDROID_UPLOAD_KEYSTORE:?set ANDROID_UPLOAD_KEYSTORE to the path of the upload keystore}"
: "${ANDROID_UPLOAD_KEYSTORE_PASSWORD:?set ANDROID_UPLOAD_KEYSTORE_PASSWORD}"
# Checked before the long build rather than after it.
if [[ ! -s "$KEYSTORE" ]]; then
    echo "Error: no keystore at $KEYSTORE." >&2
    exit 1
fi

cd "$REPO_ROOT"
VERSION=$(cargo metadata --no-deps --format-version 1 \
  | jq -r '.packages[] | select(.name=="robrix") | .version')

KEY_ALIAS_ARG=()
# cargo-makepad reads the `.makepad` file itself.
if [[ -n "${ANDROID_UPLOAD_KEY_ALIAS:-}" || ! -e "$KEYSTORE.makepad" ]]; then
    KEY_ALIAS_ARG=("--keystore-key-alias=${ANDROID_UPLOAD_KEY_ALIAS:-upload}")
fi
VERSION_CODE_ARG=()
if [[ -n "${ANDROID_VERSION_CODE:-}" ]]; then
    VERSION_CODE_ARG=("--version-code=$ANDROID_VERSION_CODE")
fi
# This keeps the function names, for readable crash reports in the Play Console. cargo-makepad moves
# them from the app into the bundle's metadata, so users don't download them.
AWS_LC_SYS_CMAKE_BUILDER=1 \
CARGO_PROFILE_RELEASE_DEBUG=false \
CARGO_PROFILE_RELEASE_STRIP=debuginfo \
CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
CARGO_PROFILE_RELEASE_LTO=fat \
MAKEPAD_KEYSTORE_PASS="$ANDROID_UPLOAD_KEYSTORE_PASSWORD" \
ROBRIX_PACKAGING_BUILD=1 \
cargo makepad android --abi=aarch64,armv7 \
  --keystore="$KEYSTORE" \
  ${KEY_ALIAS_ARG[@]+"${KEY_ALIAS_ARG[@]}"} \
  ${VERSION_CODE_ARG[@]+"${VERSION_CODE_ARG[@]}"} \
  build-aab -p robrix --release

AAB="$REPO_ROOT/target/android/makepad-android-aab/robrix/robrix-${VERSION}-android.aab"
mv "$(dirname "$AAB")/robrix.aab" "$AAB"
ls -lh "$AAB"
echo "==> Packaged $AAB"
