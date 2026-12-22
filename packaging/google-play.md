# Google Play

Google Play takes an Android App Bundle (`.aab`) rather than APKs. `build-google-play.sh` builds one
for 64-bit and 32-bit ARM devices, signs it with the upload key, and can upload it to a track:

```sh
export ANDROID_UPLOAD_KEYSTORE=/path/to/robrix-upload.keystore
export ANDROID_UPLOAD_KEYSTORE_PASSWORD=...
./packaging/build-google-play.sh                      # only build

export GOOGLE_PLAY_SERVICE_ACCOUNT=/path/to/service-account.json
export GOOGLE_PLAY_TRACK=internal                     # or alpha, beta, production
./packaging/build-google-play.sh                      # build and upload
```

The release workflow runs it for each release tag once the repository variable `GOOGLE_PLAY_TRACK`
is set, and uploads the bundle to that track. To try it without a release, run the workflow manually
with "Build Android App Bundle for Google Play". That keeps the bundle as an artifact of the run, and
only uploads it if "Upload to Google Play" is ticked too.

Google Play takes each version code only once. Robrix uses the build's date and hour (`YYYYMMDDHH`),
so two uploads need to be at least an hour apart.

## Setup

1. **Upload key.** Google signs the APKs that users get with its own copy of the app signing key. The
   upload key only proves to Google that a bundle comes from us, and the account owner can replace a
   lost one in the Play Console. To make one:
   `cargo makepad android keystore-create robrix-upload.keystore --alias=upload`
2. **Service account**, for uploads through Google's API:
   - In the [Google Cloud console](https://console.cloud.google.com), create a project, enable the
     Google Play Android Developer API in it, and create a service account with a JSON key. It needs
     no Google Cloud roles.
   - In the Play Console, open "Users and permissions" and invite the service account's email address,
     with the permission to release Robrix to the tracks it should use.
3. **Secrets.** Fill in the Google Play part of `release-secrets.env`, then run
   `upload-release-secrets.sh`.

Until the app is published for the first time, Google only takes draft releases through its API. The
script then uploads a draft, which has to be rolled out in the Play Console.
