{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
    }:
    let
      systems = [ "x86_64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
      pkgsFor =
        system:
        import nixpkgs {
          inherit system;
          overlays = [ rust-overlay.overlays.default ];
        };
      rustToolchainFor = pkgs: pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
    in
    {
      legacyPackages = forAllSystems (
        system:
        let
          pkgs = pkgsFor system;
          toolchain = rustToolchainFor pkgs;
        in
        {
          robrix =
            pkgs.callPackage
              (
                { rustPlatform }:
                rustPlatform.buildRustPackage {
                  pname = "robrix";
                  version = (fromTOML (builtins.readFile ./Cargo.toml)).package.version;
                  src = ./.;
                  nativeBuildInputs = [ pkgs.pkg-config pkgs.cmake pkgs.copyDesktopItems ];
                  desktopItems = [
                    (pkgs.makeDesktopItem {
                      name = "robrix";
                      desktopName = "Robrix";
                      comment = "Chat on Matrix";
                      exec = "robrix %u";
                      icon = "robrix";
                      categories = [ "Network" "InstantMessaging" ];
                      mimeTypes = map (scheme: "x-scheme-handler/${scheme}") [
                        "matrix" "robrix" "rs.robius.robrix"
                      ];
                      startupWMClass = "robrix";
                      startupNotify = true;
                      extraConfig."X-GNOME-UsesNotifications" = "true";
                    })
                  ];
                  preBuild = ''
                    # Build the AWS-LC version bundled with aws-lc-sys.
                    unset AWS_LC_SYS_USE_SYSTEM
                    export MAKEPAD_PACKAGE_DIR="$out/share/robrix"
                  '';
                  postInstall = ''
                    install -Dm644 resources/icon_256.png "$out/share/icons/hicolor/256x256/apps/robrix.png"
                    mkdir -p "$out/share/robrix"/{robrix,makepad_widgets}
                    cp -R resources "$out/share/robrix/robrix/"
                    cp -R ../cargo-vendor-dir/git/makepad-widgets-*/resources "$out/share/robrix/makepad_widgets/"
                  '';
                  # Makepad opens both loaders dynamically, so add them after RPATH shrinking.
                  postFixup = ''
                    patchelf --add-rpath "${pkgs.lib.makeLibraryPath [ pkgs.libglvnd pkgs.vulkan-loader ]}" "$out/bin/robrix"
                  '';
                  buildInputs = with pkgs; [
                    openssl sqlite alsa-lib libpulseaudio libGL libx11 libxcursor libxkbcommon wayland
                  ];
                  cargoDeps = ((rustPlatform.importCargoLock.override {
                    fetchgit = args:
                      let src = pkgs.fetchgit args;
                      in if args.url != "https://github.com/kevinaboos/makepad" then src
                      else pkgs.runCommand "makepad-cargo-source" {} ''
                        cp -R ${src} "$out"
                        chmod -R u+w "$out"
                        # Allow Cargo to inspect crates outside Makepad's workspace.
                        rm "$out/Cargo.toml"
                        # The importer matches by name only. Cargo.lock selects Rapier's
                        # num-traits 0.2.20 over Vulkan's 0.2.19.
                        rm "$out/libs/vulkan/num-traits/Cargo.toml"
                        # importCargoLock writes its own checksums for Git crates.
                        find "$out/libs" -name .cargo-checksum.json -delete
                      '';
                  }) {
                    lockFile = ./Cargo.lock;
                    outputHashes = {
                      "ab_glyph_rasterizer-0.1.8" = "sha256-Zq6ooHyubmiMZ9Bp9QOgSVkh6tl8JqIAfr47SiUdT38=";
                      "askar-crypto-0.3.7" = "sha256-uYafXiIALEFRLD3/fiflCvtxCrDGyqW4+/nTym33a2c=";
                      "didwebvh-resolver-0.1.0" = "sha256-+LxxjesHJXBM8Z+hDb5KkTm6pCjam/FZH2UmW/5K8rU=";
                      "matrix-sdk-0.20.0" = "sha256-vmZxIldheDOgD57Y7uu5kbeIc/+grMrUa2Dlko/iVgM=";
                      "robius-android-env-0.2.1" = "sha256-4uJuYOUREFDrJSMepTHnwfaV/IE9lvSP/yTIg9iJgas=";
                      "robius-common-0.3.1" = "sha256-jArzFwgZYyjVqUvNlHld3AZdU90CzE5XDAe+g+SSH68=";
                      "ruma-0.18.0" = "sha256-hOfJIUqeYlmrHF1n7Z++7qZADGCFVhqjBENZyD9N+e8=";
                      "sqlx-0.8.6" = "sha256-BGUl8oS9X84/p61D3FXDzmzE+aTeyorNTJpbZoTbAqc=";
                      "tsp_sdk-0.8.2" = "sha256-mqKA7BeYqnP+yex5TeYO6NMYOCfkJbzPRmazUtgqmgc=";
                    };
                  }).overrideAttrs (old: {
                    # Git and crates.io contain distinct crates with identical names and versions.
                    buildCommand = builtins.replaceStrings
                      [ ''ln -s "$crate" $out/'' ''cat "$crate/.cargo-config"'' ]
                      [
                        ''
                          dest=$out
                          if [ -e "$crate/.cargo-config" ]; then
                            dest=$out/git
                            mkdir -p "$dest"
                          fi
                          ln -s "$crate" "$dest"/''
                        ''sed 's/vendored-sources/vendored-git/g' "$crate/.cargo-config"''
                      ]
                      old.buildCommand + ''
                        cat >> "$out/.cargo/config.toml" <<EOF
                        [source.vendored-git]
                        directory = "cargo-vendor-dir/git"
                        EOF
                      '';
                  });
                }
              )
              {
                rustPlatform = pkgs.makeRustPlatform {
                  cargo = toolchain;
                  rustc = toolchain;
                };
              };
        }
      );

      packages = forAllSystems (
        system:
        let
          package = self.legacyPackages.${system}.robrix;
        in
        {
          default = package;
          robrix = package;
        }
      );
    };
}
