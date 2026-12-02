# `nix fmt` for this repo: formats both languages in one pass.
#
# Implemented as a plain shell application rather than by adding a `treefmt-nix`
# flake input, so the formatter has no dependency the build does not already
# have.
#
# `nix fmt` passes the paths it wants formatted as arguments. This ignores them
# and formats the whole tree from the repository root -- the tree is small, and
# a formatter that sometimes skips files is worse than one that always does the
# same thing.
{
  pkgs,
  rustVersion,
  pname,
  ...
}:
pkgs.writeShellApplication {
  name = "${pname}-fmt";
  runtimeInputs = [
    rustVersion
    pkgs.nixfmt
    pkgs.git
    pkgs.findutils
  ];
  text = ''
    root="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
    cd "$root"

    # rustfmt directly, not `cargo fmt`, to match nix/checks.nix exactly: a
    # formatter and its own check must never be able to disagree.
    if [ -d src ]; then
      find src tests -name '*.rs' -print0 2>/dev/null \
        | xargs -0 --no-run-if-empty rustfmt --edition 2024
    fi

    find . -name '*.nix' -print0 | xargs -0 --no-run-if-empty nixfmt
  '';
}
