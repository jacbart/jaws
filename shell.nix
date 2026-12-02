{
  pkgs ? import <nixpkgs> { },
  pname,
  rustVersion,
  version,
  ...
}:

let
  onepasswordSdk = pkgs.callPackage ./nix/onepassword-sdk.nix { };
in
pkgs.mkShell {
  name = "${pname}-${version}";
  buildInputs = with pkgs; [
    (rustVersion.override {
      extensions = [
        "rust-src"
        "rust-analyzer"
      ];
    })
    bacon
    gnumake # the Makefile is the front door for the quality gates
    cargo-deny
    cargo-audit # docs/development.md and docs/security.md both tell you to run this
    lldb
    pkg-config
    openssl
    git-cliff
    cargo-zigbuild
    protobuf
    _1password-cli
    # Demo GIF recording
    vhs
    ttyd
    ffmpeg
  ];
  nativeBuildInputs = with pkgs; [
    pkg-config
  ];

  ONEPASSWORD_SKIP_DOWNLOAD = "1";
  ONEPASSWORD_LIB_PATH = "${onepasswordSdk}/lib";

  shellHook = ''
    export PKG_CONFIG_PATH="${pkgs.openssl.dev}/lib/pkgconfig:$PKG_CONFIG_PATH"
    export OPENSSL_DIR="${pkgs.openssl.dev}"
    export OPENSSL_LIB_DIR="${pkgs.openssl.out}/lib"
    export LD_LIBRARY_PATH="${onepasswordSdk}/lib:$LD_LIBRARY_PATH"
  '';
  RUST_LOG = "debug";
  RUST_BACKTRACE = 1;
}
