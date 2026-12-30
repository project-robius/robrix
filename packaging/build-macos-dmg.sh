#!/bin/bash
#
# Build a fully codesigned, notarized, and stapled macOS DMG for Robrix,
# with the Applications-folder icon fix applied.
#
# Why this script exists:
#   1. cargo-packager's built-in DMG output triggers a macOS Tahoe bug
#      where the Applications folder icon is invisible. We have to fix
#      the DMG layout post-build, which invalidates any DMG signature.
#   2. cargo-packager 0.10.1 hard-codes `--timestamp` with no retry, and
#      Apple's timestamp service occasionally returns "A timestamp was
#      expected but was not found." When that happens, cargo-packager
#      dies and a fresh build re-hits the same flaky service.
#   3. cargo-packager's error reporting (shell.rs:86) reads `errno`
#      after a failed subprocess, which is garbage data -- it surfaces
#      as the misleading "File exists (os error 17)".
#
# Strategy: do all codesign and notarization ourselves so we can retry
# on transient timestamp failures. cargo-packager is reduced to building
# the unsigned .app and DMG layout.
#
# Flow:
#   1. Comment out signing_identity in Cargo.toml so cargo-packager
#      skips both codesign and notarize entirely.
#   2. Build the app and its notification service extension with fat LTO,
#      then run `cargo packager --release` with APPLE_* unset. Produces an
#      unsigned .app and unsigned DMG.
#   3. Codesign the standalone .app (binary first, then bundle) with
#      hardened runtime + entitlements + timestamp, retrying on
#      timestamp-service transient failures. With the extension's profile,
#      the notification service extension is bundled into
#      Contents/PlugIns and signed first.
#   4. Apply the Applications-folder icon fix to the DMG.
#   5. Mount the fixed DMG read-write, replace the unsigned .app inside
#      with our signed copy, recompress.
#   6. Codesign the DMG itself (with retry on timestamp failures).
#   7. Submit the DMG to Apple's notary service via xcrun notarytool.
#   8. Staple the notarization ticket and verify with spctl.
#
# Required environment variables (none are written into this script):
#   APPLE_ID        Apple ID email used for notarization
#   APPLE_PASSWORD  App-specific password for that Apple ID
#   APPLE_TEAM_ID   Apple Developer Team ID
#
# Optional environment variables:
#   MACOS_PROVISIONING_PROFILE  Developer ID .provisionprofile that grants communication notifications
#   MACOS_NSE_PROVISIONING_PROFILE  Developer ID .provisionprofile of the notification service extension
#       (rs.robius.robrix.nse, with the app group). Along with an app profile that also grants Push
#       Notifications and the app group, it adds the extension, so pushes show what Robrix would show,
#       and push notifications. Without it, Robrix on macOS shows only what it gets while it runs.
#   ROBRIX_PUSH_GATEWAY  the push gateway's URL (see packaging/push-notifications.md)
#   ROBRIX_APNS_PUSH_GATEWAY  another push gateway for APNs, if it isn't that one
#
# The Developer ID signing certificate name is read from
# package.metadata.packager.macos.signing_identity in Cargo.toml.
#
# Usage:
#   APPLE_ID=… APPLE_PASSWORD=… APPLE_TEAM_ID=… ./packaging/build-macos-dmg.sh

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
CARGO_TOML="$PROJECT_DIR/Cargo.toml"
ENTITLEMENTS="$PROJECT_DIR/packaging/macos/Entitlements.plist"
BG_IMAGE="$PROJECT_DIR/packaging/macos/dmg-background.png"
# Robrix shares its data with the extension through this app group (see APP_GROUP_ID in src/lib.rs).
APP_GROUP_ID="group.rs.robius.robrix"
# The extension's bundle name and bundle id suffix, like [[package.metadata.makepad.ios.extensions]] in Cargo.toml.
NSE_NAME="RobrixNSE"
NSE_BIN="robrix_nse"

cd "$PROJECT_DIR"

# --- Validate required env vars and config files ------------------------------

for var in APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID; do
    if [[ -z "${!var:-}" ]]; then
        echo "Error: $var is not set." >&2
        echo "Required env vars: APPLE_ID, APPLE_PASSWORD, APPLE_TEAM_ID" >&2
        exit 1
    fi
done

if [[ ! -f "$ENTITLEMENTS" ]]; then
    echo "Error: Entitlements file not found at $ENTITLEMENTS" >&2
    exit 1
fi
if [[ ! -f "$BG_IMAGE" ]]; then
    echo "Error: DMG background image not found at $BG_IMAGE" >&2
    exit 1
fi

# macOS won't launch an app whose restricted entitlements aren't granted by its embedded profile,
# so the communication notifications entitlement only goes in alongside a profile that grants it.
PROFILE="${MACOS_PROVISIONING_PROFILE:-}"
NSE_PROFILE="${MACOS_NSE_PROVISIONING_PROFILE:-}"
NSE_ENTITLEMENTS=
if [[ -n "$NSE_PROFILE" && -z "$PROFILE" ]]; then
    echo "Error: MACOS_NSE_PROVISIONING_PROFILE needs MACOS_PROVISIONING_PROFILE too." >&2
    exit 1
fi
if [[ -n "$PROFILE" ]]; then
    if [[ ! -f "$PROFILE" ]]; then
        echo "Error: provisioning profile not found at $PROFILE" >&2
        exit 1
    fi
    PROFILE_PLIST=$(mktemp)
    security cms -D -i "$PROFILE" > "$PROFILE_PLIST"
    profile_value() { /usr/libexec/PlistBuddy -c "Print :$1" "$PROFILE_PLIST" 2>/dev/null || true; }
    # Whether the profile's app groups include ours.
    profile_has_app_group() { profile_value Entitlements:com.apple.security.application-groups | grep -qx "[[:space:]]*$APP_GROUP_ID"; }
    TEAM_ID=$(profile_value TeamIdentifier:0)
    BUNDLE_ID=$(/usr/libexec/PlistBuddy -c "Print :CFBundleIdentifier" "$PROJECT_DIR/packaging/macos/Info.plist")
    if [[ "$(profile_value ProvisionsAllDevices)" != "true" \
        || "$(profile_value Entitlements:com.apple.application-identifier)" != "$TEAM_ID.$BUNDLE_ID" \
        || "$(profile_value Entitlements:com.apple.developer.usernotifications.communication)" != "true" ]]; then
        echo "Error: $PROFILE isn't a Developer ID profile for $BUNDLE_ID with Communication Notifications." >&2
        exit 1
    fi
    SIGNING_ENTITLEMENTS=$(mktemp)
    cp "$ENTITLEMENTS" "$SIGNING_ENTITLEMENTS"
    /usr/libexec/PlistBuddy \
        -c "Add :com.apple.application-identifier string $TEAM_ID.$BUNDLE_ID" \
        -c "Add :com.apple.developer.team-identifier string $TEAM_ID" \
        -c "Add :com.apple.developer.usernotifications.communication bool true" \
        "$SIGNING_ENTITLEMENTS"
    ENTITLEMENTS="$SIGNING_ENTITLEMENTS"

    # Push notifications only come with the extension, since without it every push would just say "New message".
    if [[ -n "$NSE_PROFILE" ]]; then
        APS_ENVIRONMENT=$(profile_value Entitlements:com.apple.developer.aps-environment)
        if [[ -z "$APS_ENVIRONMENT" ]] || ! profile_has_app_group; then
            echo "Error: $PROFILE must also grant Push Notifications and the app group $APP_GROUP_ID for the extension." >&2
            exit 1
        fi
        if [[ ! -f "$NSE_PROFILE" ]]; then
            echo "Error: provisioning profile not found at $NSE_PROFILE" >&2
            exit 1
        fi
        security cms -D -i "$NSE_PROFILE" > "$PROFILE_PLIST"
        if [[ "$(profile_value ProvisionsAllDevices)" != "true" \
            || "$(profile_value TeamIdentifier:0)" != "$TEAM_ID" \
            || "$(profile_value Entitlements:com.apple.application-identifier)" != "$TEAM_ID.$BUNDLE_ID.nse" ]] \
            || ! profile_has_app_group; then
            echo "Error: $NSE_PROFILE isn't a Developer ID profile for $BUNDLE_ID.nse with the app group $APP_GROUP_ID." >&2
            exit 1
        fi
        NSE_HAS_COMMUNICATION=$(profile_value Entitlements:com.apple.developer.usernotifications.communication)
        /usr/libexec/PlistBuddy \
            -c "Add :com.apple.developer.aps-environment string $APS_ENVIRONMENT" \
            -c "Add :com.apple.security.application-groups array" \
            -c "Add :com.apple.security.application-groups:0 string $APP_GROUP_ID" \
            "$SIGNING_ENTITLEMENTS"
        # Every app extension on macOS runs in the App Sandbox, which needs network access to fetch the pushed message.
        NSE_ENTITLEMENTS=$(mktemp)
        # PlistBuddy creates a missing file, but refuses an empty one.
        rm -f "$NSE_ENTITLEMENTS"
        /usr/libexec/PlistBuddy \
            -c "Add :com.apple.security.app-sandbox bool true" \
            -c "Add :com.apple.security.network.client bool true" \
            -c "Add :com.apple.security.application-groups array" \
            -c "Add :com.apple.security.application-groups:0 string $APP_GROUP_ID" \
            -c "Add :com.apple.application-identifier string $TEAM_ID.$BUNDLE_ID.nse" \
            -c "Add :com.apple.developer.team-identifier string $TEAM_ID" \
            "$NSE_ENTITLEMENTS"
        if [[ "$NSE_HAS_COMMUNICATION" == "true" ]]; then
            /usr/libexec/PlistBuddy -c "Add :com.apple.developer.usernotifications.communication bool true" "$NSE_ENTITLEMENTS"
        fi
    else
        echo "==> No MACOS_NSE_PROVISIONING_PROFILE, so no notification service extension and no push notifications."
    fi
    rm -f "$PROFILE_PLIST"
else
    echo "==> No MACOS_PROVISIONING_PROFILE, so notifications won't be communication notifications, and there's no push."
fi

# Read signing_identity from Cargo.toml. Use [[:space:]] -- BSD sed on macOS
# does not understand \s.
SIGNING_IDENTITY=$(sed -n 's/^signing_identity[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$CARGO_TOML")
if [[ -z "$SIGNING_IDENTITY" ]]; then
    echo "Error: signing_identity not found in Cargo.toml -- required for notarization." >&2
    exit 1
fi

# --- Codesign helper with timestamp-failure retry -----------------------------
#
# Apple's timestamp service occasionally returns "A timestamp was expected
# but was not found." That's transient -- the next attempt, possibly
# minutes later, usually succeeds. We retry with exponential backoff.
#
# kind=app : adds --entitlements + --options runtime (for .app bundles
#            and Mach-O binaries). Required for hardened runtime.
# kind=dmg : timestamp-only (codesigning a DMG file).

codesign_with_retry() {
    local target="$1"
    local kind="$2"
    # An app extension has entitlements of its own.
    local entitlements="${3:-$ENTITLEMENTS}"
    local cs_args=(--force --sign "$SIGNING_IDENTITY" --timestamp)
    if [[ "$kind" == "app" ]]; then
        cs_args+=(--entitlements "$entitlements" --options runtime)
    fi

    local max_attempts=5
    local attempt=1
    local delay=15
    local logfile
    logfile=$(mktemp)

    while (( attempt <= max_attempts )); do
        if codesign "${cs_args[@]}" "$target" >"$logfile" 2>&1; then
            # Show codesign's stderr lines (e.g. "replacing existing signature")
            # so the user can see what happened.
            cat "$logfile" >&2
            rm -f "$logfile"
            return 0
        fi

        # Codesign exited non-zero. Print what it said.
        cat "$logfile" >&2

        # Anything mentioning "timestamp" in a failure is the Apple
        # timestamp service flaking -- retry. Other failures are real
        # codesign errors and should not retry.
        if grep -qi 'timestamp' "$logfile"; then
            if (( attempt < max_attempts )); then
                echo "  -> Apple timestamp service transient failure; sleeping ${delay}s before retry $((attempt+1))/${max_attempts}..." >&2
                sleep "$delay"
                delay=$(( delay * 2 ))
            fi
            attempt=$(( attempt + 1 ))
        else
            echo "  -> codesign failed with a non-transient error; giving up." >&2
            rm -f "$logfile"
            return 1
        fi
    done

    echo "  -> codesign still failing after ${max_attempts} attempts; Apple's timestamp service is down. Try again later." >&2
    rm -f "$logfile"
    return 1
}

# --- Step 1: Clean prior build artifacts in dist/ -----------------------------

PRODUCT_VERSION=$(sed -n 's/^version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$CARGO_TOML" | head -1)
case "$(uname -m)" in
    arm64)  PACKAGER_ARCH=aarch64 ;;
    x86_64) PACKAGER_ARCH=x86_64 ;;
    *)      PACKAGER_ARCH=$(uname -m) ;;
esac
CANONICAL_DMG="$PROJECT_DIR/dist/Robrix_${PRODUCT_VERSION}_${PACKAGER_ARCH}.dmg"

echo "==> Cleaning prior build artifacts in dist/..."
rm -rf "$PROJECT_DIR/dist/Robrix.app" \
       "$PROJECT_DIR/dist/.cargo-packager" \
       "$CANONICAL_DMG"

# --- Step 2: Run cargo-packager with signing disabled -------------------------
#
# We comment out signing_identity so cargo-packager's codesign + notarize
# block (gated on `signing_identity.as_ref()` in app/mod.rs:134) is
# completely skipped. We also unset APPLE_* so cargo-packager has no
# way to find notarization credentials. Result: unsigned .app + DMG.

sed -i.bak 's/^signing_identity[[:space:]]*=/#&/' "$CARGO_TOML"

# cargo-packager copies our custom Info.plist verbatim, so the version keys in it
# would otherwise stay frozen at whatever was committed. Stamp them from Cargo.toml.
INFO_PLIST="$PROJECT_DIR/packaging/macos/Info.plist"
cp "$INFO_PLIST" "$INFO_PLIST.bak"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $PRODUCT_VERSION" "$INFO_PLIST"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $(date +%Y%m%d.%H%M)" "$INFO_PLIST"
echo "==> Info.plist version set to $PRODUCT_VERSION (build $(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$INFO_PLIST"))"

trap 'mv "$CARGO_TOML.bak" "$CARGO_TOML" 2>/dev/null && echo "Restored Cargo.toml"; mv "$INFO_PLIST.bak" "$INFO_PLIST" 2>/dev/null && echo "Restored Info.plist"' EXIT

# Fat LTO makes the app a lot smaller, like in our iOS and Android releases.
export CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1

# Each binary needs a lot of memory for that, so we build them one at a time before `cargo packager` builds both.
# It won't rebuild them as long as the MAKEPAD vars are the ones that `robius-packaging-commands` sets.
export ROBRIX_PACKAGING_BUILD=1 MAKEPAD=apple_bundle MAKEPAD_BUILD=apple_bundle MAKEPAD_PACKAGE_DIR=.
for bin in robrix "$NSE_BIN"; do
    echo "==> Building $bin..."
    env -u APPLE_ID -u APPLE_PASSWORD -u APPLE_TEAM_ID cargo build --release --bin "$bin"
done

TS_MARKER=$(mktemp)

# On GitHub's Intel Macs, `hdiutil create` sometimes fails with "Resource busy". cargo-packager
# doesn't try it again, so it gets an `hdiutil` that does.
HDIUTIL_DIR=$(mktemp -d)
cat > "$HDIUTIL_DIR/hdiutil" <<'EOF'
#!/bin/bash
if [[ "$1" == "create" ]]; then
    for _ in 1 2 3 4; do
        /usr/bin/hdiutil "$@" && exit 0
        echo "  -> Couldn't create the disk image; trying again in 15s..." >&2
        sleep 15
        rm -f "${!#}"
    done
fi
exec /usr/bin/hdiutil "$@"
EOF
chmod +x "$HDIUTIL_DIR/hdiutil"

echo "==> Running cargo packager (unsigned: we sign + notarize ourselves with retries)..."
env -u APPLE_ID -u APPLE_PASSWORD -u APPLE_TEAM_ID PATH="$HDIUTIL_DIR:$PATH" cargo packager --release
rm -rf "$HDIUTIL_DIR"

APP_PATH="$PROJECT_DIR/dist/Robrix.app"
DMG_FILE=$(find "$PROJECT_DIR/dist" -maxdepth 1 -name '*.dmg' -newer "$TS_MARKER" -print -quit)
rm -f "$TS_MARKER"

if [[ -z "$DMG_FILE" || ! -f "$DMG_FILE" ]]; then
    echo "Error: cargo packager did not produce a DMG in dist/" >&2
    exit 1
fi
if [[ ! -d "$APP_PATH" ]]; then
    echo "Error: $APP_PATH not found after cargo packager run." >&2
    exit 1
fi
echo "==> Found unsigned DMG: $DMG_FILE"

# --- Step 3: Codesign the standalone .app -------------------------------------

if [[ -n "$PROFILE" ]]; then
    cp "$PROFILE" "$APP_PATH/Contents/embedded.provisionprofile"
    echo "==> Embedded the provisioning profile"
fi

# The notification service extension, which cargo-packager doesn't know about, goes in first.
NSE_PATH="$APP_PATH/Contents/PlugIns/$NSE_NAME.appex"
if [[ -n "$NSE_ENTITLEMENTS" ]]; then
    mkdir -p "$NSE_PATH/Contents/MacOS"
    cp "$PROJECT_DIR/target/release/$NSE_BIN" "$NSE_PATH/Contents/MacOS/$NSE_BIN"
    cp "$NSE_PROFILE" "$NSE_PATH/Contents/embedded.provisionprofile"
    # The App Store and pluginkit want an extension's versions and minimum macOS to be its app's.
    APP_INFO_PLIST="$APP_PATH/Contents/Info.plist"
    app_info() { /usr/libexec/PlistBuddy -c "Print :$1" "$APP_INFO_PLIST"; }
    NSE_INFO_PLIST="$NSE_PATH/Contents/Info.plist"
    rm -f "$NSE_INFO_PLIST"
    # In two steps, since PlistBuddy crashes with more than 14 commands at once.
    /usr/libexec/PlistBuddy \
        -c "Add :CFBundleDevelopmentRegion string en" \
        -c "Add :CFBundleDisplayName string $NSE_NAME" \
        -c "Add :CFBundleExecutable string $NSE_BIN" \
        -c "Add :CFBundleIdentifier string $BUNDLE_ID.nse" \
        -c "Add :CFBundleInfoDictionaryVersion string 6.0" \
        -c "Add :CFBundleName string $NSE_NAME" \
        -c "Add :CFBundlePackageType string XPC!" \
        -c "Add :CFBundleShortVersionString string $(app_info CFBundleShortVersionString)" \
        -c "Add :CFBundleVersion string $(app_info CFBundleVersion)" \
        -c "Add :CFBundleSupportedPlatforms array" \
        -c "Add :CFBundleSupportedPlatforms:0 string MacOSX" \
        -c "Add :LSMinimumSystemVersion string $(app_info LSMinimumSystemVersion)" \
        "$NSE_INFO_PLIST"
    # Unlike iOS, macOS only hands pushes to an extension that names the subsystem for that.
    /usr/libexec/PlistBuddy \
        -c "Add :NSExtension dict" \
        -c "Add :NSExtension:NSExtensionPointIdentifier string com.apple.usernotifications.service" \
        -c "Add :NSExtension:NSExtensionPrincipalClass string RobiusNotificationService" \
        -c "Add :NSExtension:Subsystems array" \
        -c "Add :NSExtension:Subsystems:0 string NSExtensionService_Subsystem" \
        "$NSE_INFO_PLIST"
    echo "==> Bundled $NSE_PATH"
fi

echo "==> Codesigning $APP_PATH..."
xattr -cr "$APP_PATH"
if [[ -n "$NSE_ENTITLEMENTS" ]]; then
    codesign_with_retry "$NSE_PATH/Contents/MacOS/$NSE_BIN" app "$NSE_ENTITLEMENTS"
    codesign_with_retry "$NSE_PATH" app "$NSE_ENTITLEMENTS"
fi
codesign_with_retry "$APP_PATH/Contents/MacOS/robrix" app
codesign_with_retry "$APP_PATH" app
codesign --verify --verbose=2 "$APP_PATH"

# --- Step 4: Apply Applications-folder icon fix to DMG ------------------------

echo "==> Applying Applications folder icon fix to DMG..."
"$SCRIPT_DIR/fix-dmg-applications-icon.sh" "$DMG_FILE" "$BG_IMAGE"

# --- Step 5: Embed signed .app into DMG ---------------------------------------
#
# The DMG produced by cargo-packager contains the unsigned .app from
# step 2. The icon fix didn't touch the .app inside (only the
# Applications symlink and DMG-level metadata). We mount the fixed DMG
# read-write, ditto the signed .app over the unsigned one (same name,
# so the .DS_Store icon position survives), unmount, recompress.

echo "==> Embedding signed .app into DMG..."
DMG_DIR="$(dirname "$DMG_FILE")"
DMG_BASE="$(basename "$DMG_FILE" .dmg)"
DMG_RW="$DMG_DIR/${DMG_BASE}_signing.dmg"

hdiutil convert "$DMG_FILE" -format UDRW -o "$DMG_RW" >/dev/null
# cargo-packager's DMG only has about 20 MB to spare, so make room for the extension.
if [[ -n "$NSE_ENTITLEMENTS" ]]; then
    DMG_SECTORS=$(hdiutil resize -limits "$DMG_RW" 2>/dev/null | awk 'END {print $2}')
    NSE_SECTORS=$(( $(du -sk "$NSE_PATH" | cut -f1) * 2 ))
    hdiutil resize -sectors $(( DMG_SECTORS + NSE_SECTORS )) "$DMG_RW"
fi
MOUNT_OUTPUT=$(hdiutil attach "$DMG_RW" -readwrite -noverify -noautoopen)
MOUNT_DIR=$(echo "$MOUNT_OUTPUT" | grep -oE '/Volumes/.*' | head -1)
DEV_NAME=$(echo "$MOUNT_OUTPUT" | head -1 | awk '{print $1}')

if [[ -z "$MOUNT_DIR" || -z "$DEV_NAME" ]]; then
    echo "Error: failed to mount $DMG_RW" >&2
    rm -f "$DMG_RW"
    exit 1
fi

cleanup_rw() {
    hdiutil detach "$DEV_NAME" -force >/dev/null 2>&1 || true
    rm -f "$DMG_RW"
}
trap 'cleanup_rw; mv "$CARGO_TOML.bak" "$CARGO_TOML" 2>/dev/null && echo "Restored Cargo.toml"' EXIT

if [[ ! -d "$MOUNT_DIR/Robrix.app" ]]; then
    echo "Error: Robrix.app not found inside mounted DMG at $MOUNT_DIR" >&2
    exit 1
fi
rm -rf "$MOUNT_DIR/Robrix.app"
ditto "$APP_PATH" "$MOUNT_DIR/Robrix.app"

sync
sleep 2
hdiutil detach "$DEV_NAME" >/dev/null
sleep 1

rm -f "$DMG_FILE"
hdiutil convert "$DMG_RW" -format UDZO -imagekey zlib-level=9 -o "$DMG_FILE" >/dev/null
rm -f "$DMG_RW"

# RW DMG is gone; drop that part of the trap.
trap 'mv "$CARGO_TOML.bak" "$CARGO_TOML" 2>/dev/null && echo "Restored Cargo.toml"' EXIT

# --- Step 6: Codesign the DMG itself ------------------------------------------

echo "==> Codesigning DMG..."
codesign_with_retry "$DMG_FILE" dmg

# --- Step 7: Notarize ---------------------------------------------------------
#
# Apple sometimes takes hours to process a submission, and notarytool quits waiting at
# its first network error, so we keep waiting on the same submission until Apple's done.

NOTARY_AUTH=(--apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID")

echo "==> Submitting DMG for notarization..."
SUBMISSION=$(xcrun notarytool submit "$DMG_FILE" "${NOTARY_AUTH[@]}" --output-format json)
SUBMISSION_ID=$(plutil -extract id raw -o - - <<< "$SUBMISSION")

echo "==> Waiting for Apple to process submission $SUBMISSION_ID (usually minutes, sometimes hours)..."
while true; do
    xcrun notarytool wait "$SUBMISSION_ID" "${NOTARY_AUTH[@]}" || true
    STATUS=$(xcrun notarytool info "$SUBMISSION_ID" "${NOTARY_AUTH[@]}" --output-format json | plutil -extract status raw -o - - 2>/dev/null || true)
    case "$STATUS" in
        Accepted) break ;;
        Invalid|Rejected)
            xcrun notarytool log "$SUBMISSION_ID" "${NOTARY_AUTH[@]}" >&2 || true
            echo "Error: Apple's notary service marked submission $SUBMISSION_ID as $STATUS." >&2
            exit 1
            ;;
        *)
            echo "  -> Lost contact with Apple's notary service; waiting on the submission again in 30s..." >&2
            sleep 30
            ;;
    esac
done

# --- Step 8: Staple and verify ------------------------------------------------

echo "==> Stapling notarization ticket to DMG..."
# `stapler` sometimes loses its connection to Apple, so try a few times.
for attempt in 1 2 3 4 5; do
    xcrun stapler staple "$DMG_FILE" && xcrun stapler validate "$DMG_FILE" && break
    if (( attempt == 5 )); then
        echo "Error: couldn't staple the notarization ticket." >&2
        exit 1
    fi
    echo "  -> Couldn't staple the ticket; trying again in 15s..." >&2
    sleep 15
done

echo "==> Verifying DMG with spctl..."
spctl --assess --type open --context context:primary-signature --verbose "$DMG_FILE" || true

echo ""
echo "==> Done!"
echo "    DMG:      $DMG_FILE"
echo "    Identity: $SIGNING_IDENTITY"
