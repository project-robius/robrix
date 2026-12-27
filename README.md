# Robrix: a Rust Matrix client built atop [Robius](https://github.com/project-robius)

[![Robrix Matrix Chat](https://img.shields.io/matrix/robius-robrix%3Amatrix.org?server_fqdn=matrix.org&style=flat&logo=matrix&label=Robrix%20Matrix%20Chat&color=B7410E)](https://matrix.to/#/#robius-robrix:matrix.org)
[![Project Robius Matrix Chat](https://img.shields.io/matrix/robius-general%3Amatrix.org?server_fqdn=matrix.org&style=flat&logo=matrix&label=Project%20Robius%20Matrix%20Chat&color=B7410E)](https://matrix.to/#/#robius:matrix.org)

> [!TIP]
> ▶️  [Click here to download & install Robrix](https://github.com/project-robius/robrix/releases/latest) on macOS, iOS, Android, Linux, and Windows.

Robrix is a fast, powerful Matrix chat client written from scratch in Rust.

It brings some cool new features to the world of Matrix, like our signature "dockable tabs" layout
that lets you view and interact with multiple rooms or threads simultaneously.
This works just like your favorite multi-tab IDE or web browser, letting you keep tabs on as many conversations as you want.

Robrix stays sleek and smooth even under heavy usage. We designed it to be fast and light (but also feature-rich), as it's fully native on every platform: no Electron, no underlying web engine, no JavaScript, and no cruft.
Scrolling through many rooms at once with millions of messages each is no problem.
Native sliding sync logs you in quickly, and your rooms list fully syncs without a long wait.
We also went to great lengths to ensure that Robrix's room timeline view is consistent and predictable; it won't unexpectedly jump around while loading messages, images, or other room content. We've always found this to be annoying in other chat apps.

<p align="center">
  <img src="https://raw.githubusercontent.com/project-robius/files/d0568f947298ef0e4dae54f5bc6a839532a499ad/robrix_screenshots/beta8_desktop_quick_action_bar.png" alt="Robrix on macOS, with several rooms open side by side in dockable tabs, a room's member list in a side pane, and the quick action bar above a message" width="75%">
</p>

<p align="center">
  <img src="https://raw.githubusercontent.com/project-robius/files/d0568f947298ef0e4dae54f5bc6a839532a499ad/robrix_screenshots/iphone_rooms_list_dark.webp" alt="Robrix on an iPhone in the dark theme, showing the rooms list with filters for unread rooms, mentions, and more" width="24%">
  &nbsp;
  <img src="https://raw.githubusercontent.com/project-robius/files/d0568f947298ef0e4dae54f5bc6a839532a499ad/robrix_screenshots/beta8_android_polls_gifs_side_panes_framed.webp" alt="Robrix on Android in the dark theme, showing a GIF, a poll, and the threads and pinned messages side panes" width="48.78%">
</p>

## More about Robrix, Makepad, and Project Robius
Robrix is the flagship app of [Project Robius](https://github.com/project-robius), a framework for multi-platform application development in Rust, and is written atop the [Makepad UI toolkit](https://github.com/makepad/makepad/), which we also contribute to significantly.

Check out our most recent talks and presentations for more info:
  * Robrix: a complex, multi-platform app in Rust for secure chat using Matrix ([Rust China Conf 2025](https://rustcc.cn/2025conf/schedule.html))
    * Videos: [YouTube link](https://www.youtube.com/watch?v=kB-JdmG5kE4), [BiliBili Link](https://www.bilibili.com/video/BV1XJnjzKEZQ)
    * Slides:
      [PowerPoint (13MB)](https://github.com/project-robius/files/blob/6e34bb5a650a42e0e33e47dfb987424fbf58ab8a/GOSIM%20China%202025/Robrix%20Taslk%20GOSIM%20China%20Hangzhou%202025.pptx),
      [PDF version (13MB)](https://github.com/project-robius/files/blob/6e34bb5a650a42e0e33e47dfb987424fbf58ab8a/GOSIM%20China%202025/Robrix%20Taslk%20GOSIM%20China%20Hangzhou%202025.pdf)
  * Robrix: a pure Rust multi-platform app for chat and beyond ([GOSIM China 2024](https://china2024.gosim.org/schedules/robrix--a-pure-rust-multi-platform-matrix-client-and-more))
    * Videos: [YouTube link](https://www.youtube.com/watch?v=DO5C7aITVyU), [BiliBili link](https://www.bilibili.com/video/BV1BxUUYcEy5/)
    * Slides:
      [PowerPoint (25MB)](https://github.com/project-robius/files/blob/99bc71ab0eebb0a9ed1aa367253c398ff0622c6f/GOSIM%20China%202024/Robrix%20Talk%20GOSIM%20China%20October%2017%2C%202024.pdf),
      [PDF version (6MB)](https://github.com/project-robius/files/blob/main/GOSIM%20China%202024/Robrix%20Talk%20GOSIM%20China%20October%2017%2C%202024.pdf)
  * [An interview about Robrix on Matrix Live!](https://www.youtube.com/watch?v=O_bChwDHE3U)
  * Robrix: a Matrix chat client and more ([GOSIM Europe 2024](https://europe2024.gosim.org/schedule#fediverse))
    * Videos: [YouTube link](https://www.youtube.com/watch?v=P8RGF942A5g), [BiliBili link](https://www.bilibili.com/video/BV1oS411N7k6/)
    * Slides:
      [PowerPoint (22MB)](https://github.com/project-robius/files/raw/3ac0a9d2e9f3c78ea51b4875abe02d288fa3685f/RustNL%202024%20and%20GOSIM%20Europe%202024/Robrix%20Talk%20GOSIM%20Europe%20May%206,%202024.pptx),
      [PDF version (16MB)](https://github.com/project-robius/files/blob/3ac0a9d2e9f3c78ea51b4875abe02d288fa3685f/RustNL%202024%20and%20GOSIM%20Europe%202024/Robrix%20Talk%20GOSIM%20Europe%20May%206%2C%202024.pdf)


The following table shows which host systems can currently be used to build Robrix for which target platforms.
| Target Platform | Host OS         | Builds? | Runs? |
| --------------- | --------------- | ------- | ----- |
| macOS           | macOS           | ✅      | ✅    |
| Linux           | Linux           | ✅      | ✅    |
| Windows         | Windows         | ✅      | ✅    |
| Android         | *Any*           | ✅      | ✅    |
| iOS             | macOS           | ✅      | ✅    |


## Known issues

> [!IMPORTANT]
> Robrix only works with Matrix homeservers that support native Sliding Sync, just like other modern clients (e.g., Element X).


## Building & Running Robrix on Desktop
1. First, [install Rust](https://www.rust-lang.org/tools/install).

2. Install required dependencies based on your dev system:
   * **macOS**: [install Homebrew](https://brew.sh/), then run `brew install cmake`
   * **Windows**: [install Chocolatey](https://chocolatey.org/install), then run `choco install cmake` (or just install `cmake` using Visual Studio)
   * **Linux** or **WSL** on Windows: install the build tools and development libraries for SQLite, X11/Wayland, and ALSA/PulseAudio using your distro's instructions below.

     <details open>
     <summary>Debian / Ubuntu / Linux Mint (<code>apt</code>)</summary>

     ```sh
     sudo apt-get update
     sudo apt-get install build-essential git cmake llvm clang libclang-dev \
       libsqlite3-dev pkg-config binfmt-support libxcursor-dev libx11-dev \
       libasound2-dev libpulse-dev libwayland-dev libxkbcommon-dev libdrm-dev
     ```

     </details>

     <details>
     <summary>Arch Linux / Manjaro / EndeavourOS (<code>pacman</code>)</summary>

     ```sh
     sudo pacman -Syu --needed base-devel git cmake llvm clang sqlite pkgconf \
       libxcursor libx11 alsa-lib libpulse wayland libxkbcommon libdrm
     ```

     </details>

     <details>
     <summary>Omarchy (Arch Linux: <code>pacman</code>)</summary>

     ```sh
     omarchy update
     sudo pacman -S --needed base-devel git cmake llvm clang sqlite pkgconf \
       libxcursor libx11 alsa-lib libpulse wayland libxkbcommon libdrm
     ```

     </details>

     <details>
     <summary>Fedora / RHEL / Rocky Linux / AlmaLinux (<code>dnf</code>)</summary>

     ```sh
     sudo dnf install --refresh gcc gcc-c++ make git cmake llvm clang \
       clang-devel sqlite-devel pkgconf-pkg-config libXcursor-devel libX11-devel \
       alsa-lib-devel pulseaudio-libs-devel wayland-devel libxkbcommon-devel \
       libdrm-devel
     ```

     RHEL may require the CodeReady Linux Builder repository; Rocky Linux and AlmaLinux may require CRB (PowerTools on version 8) for development packages.
     Enable the appropriate repository for your distro and release if a package is unavailable.

     </details>

     <details>
     <summary>OpenMandriva Lx (<code>dnf</code>)</summary>

     ```sh
     sudo dnf install --refresh clang make git cmake pkgconf \
       lib64x11-devel lib64xcursor-devel lib64asound-devel \
       lib64pulseaudio-devel lib64wayland-devel lib64xkbcommon-devel \
       lib64drm-devel
     ```

     </details>

     <details>
     <summary>openSUSE / SUSE (<code>zypper</code>)</summary>

     On openSUSE, run:

     ```sh
     sudo zypper refresh
     sudo zypper install gcc gcc-c++ make git cmake llvm clang \
       clang-devel sqlite3-devel pkgconf-pkg-config libXcursor-devel libX11-devel \
       alsa-devel libpulse-devel wayland-devel libxkbcommon-devel libdrm-devel
     ```

     SUSE Linux Enterprise has different repository requirements: SLE 15 offers a Development Tools module, while SLE 16 requires a community repository for Clang/libclang.
     See [SUSE's toolchain documentation](https://documentation.suse.com/sles-sap/16.0/html/SLE-packages-lifecycle/#packages-lifecycle-toolchain-llvm) for details on SLE 16.

     </details>

     <details>
     <summary>Void Linux (<code>xbps</code>)</summary>

     ```sh
     sudo xbps-install -Su
     sudo xbps-install base-devel git cmake llvm clang libclang \
       sqlite-devel pkg-config libXcursor-devel libX11-devel alsa-lib-devel \
       pulseaudio-devel wayland-devel libxkbcommon-devel libdrm-devel
     ```

     If the first command updates XBPS itself, run it again before installing the dependencies.
     On Void's musl variant, also follow the musl build note under Alpine below.

     </details>

     <details>
     <summary>Gentoo (Portage: <code>emerge</code>)</summary>

     ```sh
     sudo emerge --sync
     sudo emerge --ask dev-vcs/git dev-build/cmake llvm-core/llvm \
       llvm-core/clang dev-db/sqlite virtual/pkgconfig x11-libs/libXcursor \
       x11-libs/libX11 media-libs/alsa-lib media-libs/libpulse dev-libs/wayland \
       x11-libs/libxkbcommon x11-libs/libdrm
     ```

     </details>

     <details>
     <summary>NixOS / Nix (development shell)</summary>

     With a recent `nixpkgs` channel configured, enter this development shell and perform steps 3 and 4 inside it.
     The shell supplies Rust, the build tools, and the library paths needed by bindgen and Makepad.

     ```sh
     nix-shell --expr '
       let
         pkgs = import <nixpkgs> {};
         libraries = with pkgs; [
           sqlite libx11 libxcursor libxi libxrandr alsa-lib
           libpulseaudio wayland libxkbcommon libdrm libglvnd vulkan-loader dbus
           fontconfig
         ];
       in pkgs.mkShell {
         nativeBuildInputs = with pkgs; [
           cargo rustc git cmake pkg-config llvmPackages.llvm
           llvmPackages.clang rustPlatform.bindgenHook
         ];
         buildInputs = libraries;
         LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath libraries
           + ":/run/opengl-driver/lib";
       }
     '
     ```

     When using Nix on another Linux distro, you may also need [nixGL](https://github.com/nix-community/nixGL) to use the host's graphics drivers.

     </details>

3. Obtain the Robrix source code, e.g., by cloning this repo:
   ```sh
   git clone https://github.com/project-robius/robrix.git
   cd robrix
   ```

4. Finally, build and run Robrix.
   ```sh
   cargo run --release
   ```   

> [!TIP]
> If you get a build error from `aws-lc-sys` about a **"COMPILER BUG DETECTED"** related to `memcmp`
> ([GCC #95189](https://gcc.gnu.org/bugzilla/show_bug.cgi?id=95189)),
> your GCC version is too old (GCC 9 and earlier are affected).
> The easiest fix is to build using `clang` instead:
> ```sh
> CC=clang CXX=clang++ cargo run --release
> ```
> Alternatively, upgrade GCC to version 10 or newer.


## Building & Running Robrix on Mobile: Android, iOS, iPadOS

1. Follow all steps in the previous section about desktop builds.

2. Install the `cargo-makepad` build tool from the exact Makepad commit that Robrix uses:
   ```sh
   eval "$(bash .github/actions/setup-cargo-makepad/scripts/resolve-makepad-rev.sh)"
   cargo install --force --git "$repo" --rev "$rev" cargo-makepad
   ```
    * On Windows, skip the first line, and replace `$repo` and `$rev` with the URL and commit hash of `makepad-widgets` in `Cargo.lock`.
    * Run this again whenever Robrix updates Makepad, because the two must match.

### Android
3. Use `cargo-makepad` to install the Android toolchain with the full NDK included:
   ```sh
   cargo makepad android install-toolchain --full-ndk
   ```

4. Build and run Robrix using `cargo-makepad`:
   ```sh
   cargo makepad android run -p robrix --release
   ```
    * You'll need to connect a physical Android device with developer options enabled, or start up an emulator using Android Studio.
        * Android 8.0 (API version 26) or newer is required.
    * The above builds for 64-bit ARM (`arm64-v8a`). To build for a device with a 32-bit ARM system (`armeabi-v7a`), pass `--abi=armv7` before the subcommand in both steps 3 and 4:
      ```sh
      cargo makepad android --abi=armv7 install-toolchain --full-ndk
      cargo makepad android --abi=armv7 run -p robrix --release
      ```


### iOS / iPadOS
3. Use `cargo-makepad` to install the iOS toolchain:
   ```sh
   cargo makepad apple ios install-toolchain
   ```

4. Perform the following one-time setup steps:
   1. If running on a real iOS device, [enable Developer Mode on your device](https://developer.apple.com/documentation/xcode/enabling-developer-mode-on-a-device):
      Settings → Privacy & Security → Developer Mode → turn on Developer Mode and reboot.
   2. Ensure your Apple Developer account is properly set up on your Mac.
   3. Create an empty "dummy" project in Xcode:
      * File → New → Project to create a new "App"
      * Set the Product Name as **`robrix`**. (used in the `--app` argument later)
      * Set the Organization Identifier to a value of your choice, e.g.,  **`rs.robius`**. (used in the `--org` argument later)
      * For Project Signing & Capabilities, select the proper Apple Developer team account.
   4. In Xcode, Build/Run this project once to install and run the app on the simulator (or device).
   5. Once the simulator or device has the empty "dummy" app installed and running properly, then you're ready to build the actual Robrix application below.

#### Running on an iOS simulator
5. If you're using an iOS simulator, do the following:
   ```sh
   cargo makepad apple ios \
     --org=rs.robius \
     --app=robrix \
     run-sim -p robrix --release
   ```
> [!TIP]
> If you get errors from the simulator, update your simulator tooling:
> ```sh
> xcodebuild -downloadPlatform iOS
> ```


#### Running on a real iOS device
5. Push notifications need [two provisioning profiles](packaging/push-notifications.md#apple-platforms) that only Project Robius's Apple Developer team can create.
   If you're not on that team, build without push notifications by removing two things from Robrix's `Cargo.toml`:
    * the `entitlements` line in the `[package.metadata.makepad.ios]` section
    * the whole `[[package.metadata.makepad.ios.extensions]]` section

6. Run the following command to show all provisioning profiles, signing identities, and device identifiers on your Mac.
   ```sh
   cargo makepad apple list
   ```
    * You must select which values you need to use for each of the 3 above items.
    * If you get an error from the above command, then please ensure you performed the full iOS setup instructions above, and that you have a valid Apple Developer account with certificates installed on your Mac.

7. Run the following command, filling in the **unique starting characters** chosen above.
   ```sh
   cargo makepad apple ios \
     --profile=<unique-starting-hex-string> \
     --cert=<UNIQUE_STARTING_HEX_STRING> \
     --device=<UNIQUE-STARTING-HEX-STRING> \
     --org=rs.robius \
     --app=robrix \
     run-device -p robrix --release
   ```

# Feature status tracker

These are generally sorted in order of priority. If you're interested in helping out with anything here, please reach out via a GitHub issue or on our Robius matrix channel.

### Basic room views and fundamental actions
- [x] View list of joined rooms
- [x] View timeline of events in a single room
- [x] Fetch and display room avatars
- [x] Fetch user profiles (displayable names)
- [x] Cache user profiles and avatars
- [x] Cache fetched media on a per-room basis 
- [x] Fetch and display user profile avatars
- [x] Backwards pagination to view a room's older history
- [x] Dynamic backwards pagination based on scroll position/movement: https://github.com/project-robius/robrix/issues/109
- [x] Loading animation while waiting for pagination request: https://github.com/project-robius/robrix/issues/109
- [x] Stable vertical position of events during timeline update
- [x] Display simple plaintext messages
- [x] Display image messages (PNG, JPEG)
- [x] HTML (rich text) formatting for message bodies
- [x] Display reactions (annotations)
- [x] Handle opening links on click
- [x] Linkify plaintext hyperlinks
- [x] Show reply previews above messages: https://github.com/project-robius/robrix/issues/82
- [x] Send standalone messages
- [x] Interactive reaction button, send reactions: https://github.com/project-robius/robrix/issues/115
- [x] Show reply button, send reply: https://github.com/project-robius/robrix/issues/83
- [x] Edit existing messages
- [x] E2EE device verification, decrypt message content: https://github.com/project-robius/robrix/issues/116



### Auxiliary features, login, registration, settings
- [x] Persistence of app session to disk: https://github.com/project-robius/robrix/issues/112
- [x] Username/password login screen: https://github.com/project-robius/robrix/issues/113
- [x] SSO, other 3rd-party auth providers login screen: https://github.com/project-robius/robrix/issues/114
- [x] Client logout, with server-side logout and app state reset: https://github.com/project-robius/robrix/pull/432
- [x] Side panel showing detailed user profile info (click on their Avatar)
- [x] Ignore (block) and unignore (unblock) users
- [x] Display read receipts besides messages: https://github.com/project-robius/robrix/pull/162
- [x] Mention users within a room (or the whole `@room`): https://github.com/project-robius/robrix/issues/452
- [x] Dedicated view of direct messages (DMs): https://github.com/project-robius/robrix/issues/139
- [x] Keyword filters for the list of all rooms: https://github.com/project-robius/robrix/issues/123
- [x] Collapsible/expandable view of contiguous "small" events: https://github.com/project-robius/robrix/issues/118
- [ ] Display multimedia (audio/video) messages: https://github.com/project-robius/robrix/issues/120
- [x] Display animated image/gif formats: https://github.com/project-robius/robrix/issues/1133
- [x] User settings screen
- [x] Dedicated view of spaces: https://github.com/project-robius/robrix/pull/636
- [x] Link previews beneath messages: https://github.com/project-robius/robrix/issues/81, https://github.com/project-robius/robrix/pull/585
- [ ] Search messages within a room: https://github.com/project-robius/robrix/issues/122
- [ ] Room browser, search for public rooms
- [x] Accept/reject room invites
- [x] Join room by accepting invite
- [x] Join room by searching for room address, room ID, or via a Matrix link
- [x] Knock on room (request to join)
- [x] Leave joined and invited rooms
- [x] Room settings/info screen (https://github.com/project-robius/robrix/pull/1239)
- [x] List of members within a room (https://github.com/project-robius/robrix/pull/1094)
- [x] List of pinned messages within a room (https://github.com/project-robius/robrix/pull/1096)
- [x] List of threads within a room (https://github.com/project-robius/robrix/pull/1101)
- [x] Administrative abilities: ban, kick, mass delete messages, etc
- [x] Offline mode with persistent event cache: https://github.com/project-robius/robrix/pull/445


## Packaging Robrix for Distribution on Desktop Platforms

> [!TIP]
> We already have [pre-built releases of Robrix](https://github.com/project-robius/robrix/releases) available for download.


1. Install `cargo-packager`:
```sh
rustup update stable  ## Rust version 1.79 or higher is required
cargo +stable install --force --locked cargo-packager
```
For posterity, these instructions have been tested on `cargo-packager` version 0.10.1, which requires Rust v1.79.

2. Install the `robius-packaging-commands` crate with the `makepad` feature enabled:
```sh
cargo install --locked --git https://github.com/project-robius/robius-packaging-commands.git
```

3. Then run the packaging command, which must build in release mode:
```sh
cargo packager --release ## --verbose is optional
```
  * On Windows, the cmd prompt console is hidden automatically for packaged builds only. See the `hide_windows_console` cargo feature in our Cargo.toml.


### Platform-specific considerations
Note that due to platform restrictions, you can currently only build:
* Linux packages on a Linux OS machine
* Windows installer executables on a Windows OS machine
* macOS disk images / app bundles on a macOS machine
* iOS apps on a macOS machine.
* Android, on a machine with any OS!

There are some additional considerations when packaging Robrix for macOS:

> [!IMPORTANT]
> You will see a .dmg window pop up — please leave it alone, it will auto-close once the packaging procedure has completed.

> [!TIP]
> macOS packages ship Robrix's Metal shaders precompiled, so its first launch doesn't spend seconds compiling them.
> That needs `robius-packaging-commands` 0.5 or newer (rerun step 2 above to update it) and Xcode's Metal toolchain (`xcodebuild -downloadComponent MetalToolchain`).
> Without the toolchain, the package still builds, just without the precompiled shaders. With a `robius-packaging-commands` older than 0.4.2, the packaged app can't find its fonts and icons.

> [!TIP]
> If you receive the following error:
>
> ```
> ERROR cargo_packager::cli: Error running create-dmg script: File exists (os error 17)
> ```
>
> then open Finder and unmount any Robrix-related disk images, then try the above `cargo packager` command again.

> [!TIP]
> If you receive an error like so:
>
> ```
> Creating disk image...
> hdiutil: create failed - Operation not permitted
> could not access /Volumes/Robrix/Robrix.app - Operation not permitted
> ```
>
> then you need to grant "App Management" permissions to the app in which you ran the `cargo packager` command, e.g., Terminal, Visual Studio Code, etc.
> To do this, open `System Preferences` → `Privacy & Security` → `App Management`,
> and then click the toggle switch next to the relevant app to enable that permission.
> Then, try the above `cargo packager` command again.

After the command completes, you should see both the `Robrix.app` and the `.dmg` in the `dist/` directory.
You can immediately double-click the `Robrix.app` bundle to run it, or you can double-click the `.dmg` file to

> Note that the `.dmg` is what should be distributed for installation on other machines, not the `.app`.

If you'd like to modify the .dmg background, here is the [Google Drawings file used to generate the MacOS .dmg background image](https://docs.google.com/drawings/d/10ALUgNV7v-4bRTIE5Wb2vNyXpl2Gj3YJcl7Q2AGpvDw/edit?usp=sharing).
