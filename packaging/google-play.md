# Google Play

Google Play takes an Android App Bundle (`.aab`) rather than APKs. `build-google-play.sh` builds one
for 64-bit and 32-bit ARM devices, and signs it with the upload key:

```sh
export ANDROID_UPLOAD_KEYSTORE=/path/to/robrix-upload.keystore
export ANDROID_UPLOAD_KEYSTORE_PASSWORD=...
./packaging/build-google-play.sh
```

The bundle also contains the names of all functions, so that the Play Console can show them in crash
reports. They aren't part of what users download.

The release workflow runs it for each release tag once the repository variable `GOOGLE_PLAY_TRACK`
is set, and releases the bundle to that track (`internal`, `alpha`, `beta` or `production`) with
`upload-google-play.sh`. To try it without a release, run the workflow manually with "Build Android
App Bundle for Google Play". That keeps the bundle as an artifact of the run. It's only uploaded if
"Upload to Google Play" is ticked too, and only from `main`. A bundle that you built on your own
machine can be uploaded in the Play Console.

The release on GitHub then gets the APK that Google Play makes from the bundle, instead of our own ones
for each CPU type. Google signs it with the same key as the app on Google Play, so people can switch
between the two without uninstalling Robrix. `download-google-play-apk.sh` downloads it once it's ready.
If only that job fails, re-run just that one, since Google doesn't take the same bundle twice.

Google Play takes each version code only once. Robrix uses the build's date and hour (`YYYYMMDDHH`),
so two uploads need to be at least an hour apart.

"What's new" on Google Play is the introduction of the release's notes: everything above the first
heading in `docs/RELEASE_NOTES_<tag>.md`, which also becomes the description of the release on GitHub.
Google allows 500 characters, so paragraphs that don't fit are left out. Without that file, it's a link
to the releases on GitHub.

## Setup

1. **Upload key.** Google signs the APKs that users get with its own copy of the app signing key. The
   upload key only proves to Google that a bundle comes from us, and the account owner can replace a
   lost one in the Play Console. To make one:
   `cargo makepad android keystore-create robrix-upload.keystore --alias=upload`
2. **Service account**, for uploads through Google's API. GOSIM's is in the Google Cloud project
   `robrix-releases`. It has no key: Google trusts the release workflow itself. To set up another one:
   - In the [Google Cloud console](https://console.cloud.google.com), create a project, and enable the
     Google Play Android Developer API, the IAM Service Account Credentials API and the Security Token
     Service API in it. Create a service account, which needs no Google Cloud roles.
   - Under "Workload Identity Federation", create a pool with an OpenID Connect provider for the issuer
     `https://token.actions.githubusercontent.com`. Map `google.subject` to `assertion.sub`, and
     `attribute.repository_id` to `assertion.repository_id`. This condition keeps out everything but
     the release workflow, on `main` or a release tag (`712673423` is the repository's id on GitHub):
     ```
     assertion.repository_id == '712673423' && (assertion.workflow_ref == 'project-robius/robrix/.github/workflows/release.yml@refs/heads/main' || assertion.workflow_ref.startsWith('project-robius/robrix/.github/workflows/release.yml@refs/tags/v'))
     ```
   - In the pool, grant access to the service account for that `repository_id`, then put the names of
     the provider and the service account in the `for_google_play` job of `release.yml`.
   - In the Play Console, open "Users and permissions" and invite the service account's email address,
     with the permission to release Robrix to the tracks it should use.
3. **Secrets.** Fill in the Google Play part of `release-secrets.env`, then run
   `upload-release-secrets.sh`.

Until the app is published for the first time, Google only takes draft releases through its API. The
script then uploads a draft, which has to be rolled out in the Play Console. While Google reviews
earlier changes, the upload fails rather than cancel their review. Re-run the failed job once that's
done; until then, the release on GitHub has no Android APK.
