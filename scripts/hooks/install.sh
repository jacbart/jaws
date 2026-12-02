#!/usr/bin/env bash
# Install the git hooks. `.git/hooks` is not tracked, so this cannot be done by
# checking files in -- it has to be run once per clone (`make hooks`).
#
# Symlinks rather than copies, so editing scripts/hooks/* takes effect without
# reinstalling.
set -euo pipefail

ROOT="$(git rev-parse --show-toplevel)"
HOOK_DIR="$(git rev-parse --git-path hooks)"
mkdir -p "$HOOK_DIR"

for hook in pre-commit pre-push; do
	src="$ROOT/scripts/hooks/$hook"
	dest="$HOOK_DIR/$hook"
	if [ -e "$dest" ] && [ ! -L "$dest" ]; then
		echo "refusing to replace existing non-symlink hook: $dest" >&2
		echo "move it aside first" >&2
		exit 1
	fi
	ln -sfn "$src" "$dest"
	echo "installed $hook -> $src"
done

echo
echo "pre-commit: formatting only (fast)."
echo "pre-push:   make check (the full gate)."
echo "Set JAWS_SKIP_HOOKS=1 to bypass either one."
