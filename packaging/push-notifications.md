# Push notifications

Robrix registers each account with a push service through `robius-push`, and sets a pusher for it
on the account's homeserver, which then pushes new messages to the device. Its pushers use the
`event_id_only` format, so a push only carries room and event IDs, and Robrix fetches and decrypts
the message itself. If it can't get the message in time, e.g., because the homeserver is too slow, it
shows "New message" until its next sync.

| Push service | Platforms | Matrix push gateway |
|---|---|---|
| UnifiedPush distributors, e.g. ntfy | Android, Linux | The distributor's own, else UnifiedPush's public one |
| Google Play services | Android | Robrix's gateway, else UnifiedPush's public FCM gateway |
| APNs | iOS, macOS | Robrix's gateway; without one, push is unavailable |

After Robrix sets a new pusher, and when the user taps Send Test Notification in the notification
settings, it sends the pusher's gateway a test push from the device. It only does that while it's the
active app, so the test push doesn't show, and while the OS lets it show notifications. Once a test
push that the user asked for comes back, Robrix shows a test notification. If the push doesn't come
back, or registering with a push service fails, Robrix moves to the next push service on the device.
With none left, it registers with the same one once more. It skips a failed one for a day, and after
that until it can test it again.

## Encrypted rooms

A homeserver can't read encrypted messages, so it can't tell which ones mention the user, have one of
their keywords in them, or are calls. It pushes none from rooms where only those notify the user, e.g.,
while "Room messages" is off in the notification settings.

For accounts with settings like that, Robrix adds a push rule, `rs.robius.robrix.encrypted_messages`,
that has the homeserver push every encrypted message, except those from muted rooms. Robrix decrypts
each one and only shows the ones that notify the user. It removes the rule once the settings don't call
for it anymore, or no device with Robrix is left. See `src/push/encrypted_messages.rs`.

Homeservers that email their users about the messages they missed would include all of these too.
So an account with email notifications doesn't get the rule, unless the user turns those off in the
notification settings.

## Robrix's push gateway

Robrix's gateway is [robius-push-gateway](https://github.com/project-robius/robius-push-gateway). Its
README says how to deploy it and which pushers it takes. It holds Robrix's APNs key, and a VAPID key
pair that Android devices register with Google Play services.

Builds take the gateway's URL, `https://<host>/_matrix/push/v1/notify` (homeservers refuse other
paths), from `ROBRIX_PUSH_GATEWAY`:

```sh
export ROBRIX_PUSH_GATEWAY=https://push.example.org/_matrix/push/v1/notify
./packaging/build-ios-testflight.sh   # or build-macos-dmg.sh, or any cargo or cargo-makepad build
```

When it's unset or empty, builds use `DEFAULT_PUSH_GATEWAY` in `src/push/pusher.rs`, the gateway
that GOSIM runs on Cloudflare, at `https://push.robius.rs/_matrix/push/v1/notify`.
`PUSH_GATEWAY_VAPID_KEY` there is the gateway's VAPID public key: a gateway with another key pair
needs it changed too. Every Android device that uses Google Play services then registers
again, with a new endpoint.

APNs pushers can use another gateway, set in `ROBRIX_APNS_PUSH_GATEWAY`, e.g. Sygnal.

The release workflow takes the URLs from the repository variables (Settings → Secrets and variables
→ Actions → Variables): `ROBRIX_PUSH_GATEWAY` for its Android, iOS and macOS builds, and
`ROBRIX_APNS_PUSH_GATEWAY`, if it's set, for iOS and macOS.

## Apple platforms

Robrix's notification service extension (`src/bin/robrix_nse.rs`) shows each push the way Robrix
would. It reads Robrix's data through an app group, so both need App IDs and provisioning profiles:

| App ID | Capabilities |
|---|---|
| `rs.robius.robrix` | Push Notifications, App Groups (`group.rs.robius.robrix`), Communication Notifications |
| `rs.robius.robrix.nse` | App Groups (`group.rs.robius.robrix`) |

Regenerate the profiles after adding capabilities. Builds signed with a development profile, and the
simulator, get pushes through APNs's sandbox (app ID `<bundle id>.apns.dev`). TestFlight, App Store
and Developer ID builds use production (`<bundle id>.apns`). The gateway's `APNS_TOPICS` must list
the bundle ID.

The release workflow needs these secrets, each a profile in base64:

| Secret | Profile |
|---|---|
| `APPLE_PROVISIONING_PROFILE` | App Store, `rs.robius.robrix` |
| `APPLE_NSE_PROVISIONING_PROFILE` | App Store, `rs.robius.robrix.nse` |
| `APPLE_MACOS_PROVISIONING_PROFILE` | Developer ID, `rs.robius.robrix` |
| `APPLE_MACOS_NSE_PROVISIONING_PROFILE` | Developer ID, `rs.robius.robrix.nse` |

The DMG only gets the extension, and push, with both macOS profiles (see `build-macos-dmg.sh`).

### The filtering entitlement on iOS

The extension hides some pushes: Robrix's test pushes, and messages that turn out not to notify
once decrypted. That works as is on macOS. On iOS, only an extension with Apple's notification
filtering entitlement (`com.apple.developer.usernotifications.filtering`) can hide a push right away,
and Apple grants it on request. Without it, those pushes are in the list of notifications for a few
milliseconds, without popping up or making a sound, until the extension takes them down.
Once it's granted for `rs.robius.robrix.nse`, regenerate the extension's iOS profile and add the
entitlement to `packaging/ios/RobrixNSE.entitlements`.
