# Quality gates, as derivations.
#
# `nix flake check` is the authoritative gate for this repo: jaws deliberately
# runs no hosted CI, so "it passed on my machine" has to mean something. Each
# check below is hermetic -- same inputs, same result, any machine.
#
# Two things are NOT here, and that is a decision rather than an oversight:
#
#   * `cargo audit`
#   * `cargo deny check advisories`
#
# Both fetch an advisory database over the network, and the Nix build sandbox
# has none. They live in the Makefile (`make audit`) and in
# `scripts/release.sh`, which is where a network-dependent check belongs.
{
  pkgs,
  self,
  rustVersion,
  pname,
  # The native package from ./default.nix. Overridden below so the lint checks
  # reuse its vendored `cargoLock` instead of vendoring a second time.
  package,
  ...
}:
let
  inherit (pkgs) lib;
  src = lib.cleanSource self;

  # Both `fmt` and the `nix fmt` formatter drive rustfmt directly rather than
  # going through `cargo fmt`, which would run `cargo metadata` and want the
  # registry. Passing the files explicitly also means a source file that is not
  # reachable from a crate root still gets checked.
  rustFiles = "$(find src tests -name '*.rs' -print)";

  # A lint-only variant of the package: same vendored dependencies, but it
  # builds nothing, installs nothing and skips the test suite.
  lintOnly =
    name: extraInputs: command:
    package.overrideAttrs (old: {
      pname = "${pname}-${name}";
      nativeBuildInputs = (old.nativeBuildInputs or [ ]) ++ extraInputs;
      buildPhase = ''
        runHook preBuild
        ${command}
        runHook postBuild
      '';
      # `test` already runs the suite; running it again in every lint check
      # would triple the wall time of `nix flake check`.
      doCheck = false;
      installPhase = ''
        runHook preInstall
        touch $out
        runHook postInstall
      '';
      # default.nix wraps $out/bin/jaws, which this derivation never produces.
      postInstall = "";
    });
in
{
  # `buildRustPackage` runs `cargo test` in its checkPhase, so the package
  # itself is the test gate. Referencing it rather than duplicating it means
  # `nix flake check` and `nix build` share one build.
  test = package;

  fmt = pkgs.runCommand "${pname}-fmt" { nativeBuildInputs = [ rustVersion ]; } ''
    cd ${src}
    rustfmt --check --edition 2024 ${rustFiles}
    touch $out
  '';

  clippy = lintOnly "clippy" [ ] "cargo clippy --all-targets -- -D warnings";

  # licenses/bans/sources only -- see the note at the top of this file.
  deny = lintOnly "deny" [ pkgs.cargo-deny ] "cargo deny check licenses bans sources";

  nixfmt = pkgs.runCommand "${pname}-nixfmt" { nativeBuildInputs = [ pkgs.nixfmt ]; } ''
    cd ${src}
    nixfmt --check $(find . -name '*.nix' -print)
    touch $out
  '';
}
