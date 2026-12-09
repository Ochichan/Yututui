{
  description = "YuTuTui! (ytt) - terminal UI for YouTube Music";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      forAllSystems = f:
        nixpkgs.lib.genAttrs systems (system: f system nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (system: pkgs:
        let
          lib = pkgs.lib;
          yututui = pkgs.rustPlatform.buildRustPackage {
            pname = "yututui";
            version = "1.8.2"; # keep in sync with Cargo.toml

            src = lib.cleanSourceWith {
              src = ./.;
              filter = path: type:
                let base = baseNameOf path;
                in base != "target" && base != "result" && lib.cleanSourceFilter path type;
            };

            cargoLock.lockFile = ./Cargo.lock;

            nativeBuildInputs = [ pkgs.makeWrapper pkgs.pkg-config ];
            buildInputs = lib.optionals pkgs.stdenv.isLinux [ pkgs.openssl ];

            # Prefix mpv/ffmpeg; suffix yt-dlp so a newer user-installed yt-dlp takes precedence.
            postFixup = ''
              wrapProgram $out/bin/ytt \
                --prefix PATH : ${lib.makeBinPath [ pkgs.mpv pkgs.ffmpeg ]} \
                --suffix PATH : ${lib.makeBinPath [ pkgs.yt-dlp ]}
            '';

            meta = {
              description = "A fast terminal UI for YouTube Music (search, radio, lyrics, album art, downloads)";
              homepage = "https://github.com/Ochichan/Yututui";
              license = lib.licenses.mit;
              mainProgram = "ytt";
              platforms = systems;
            };
          };
        in
        {
          default = yututui;
          yututui = yututui;
        });

      apps = forAllSystems (system: _pkgs: {
        default = {
          type = "app";
          program = "${self.packages.${system}.default}/bin/ytt";
        };
        yututui = self.apps.${system}.default;
      });

      devShells = forAllSystems (system: pkgs: {
        default = pkgs.mkShell {
          nativeBuildInputs = [ pkgs.pkg-config ];
          buildInputs = [
            pkgs.cargo
            pkgs.rustc
            pkgs.clippy
            pkgs.rust-analyzer
            pkgs.mpv
            pkgs.yt-dlp
            pkgs.ffmpeg
          ] ++ pkgs.lib.optionals pkgs.stdenv.isLinux [ pkgs.openssl ];
        };
      });

      formatter = forAllSystems (_system: pkgs: pkgs.nixpkgs-fmt);
    };
}
