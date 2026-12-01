#!/bin/sh
# Replace the `OWNER` placeholder in the repository URLs
# (https://github.com/OWNER/morse-rs) with a GitHub user or organisation,
# in every tracked file: Cargo.toml, README.md, the Python and npm package
# metadata and the docs.
#
#   scripts/set-owner.sh <github-user>
#
# Prints each file it changed. Running it again changes nothing (the
# placeholder is gone), so it is safe to repeat. Review with `git diff`.
set -e
cd "$(dirname "$0")/.."
if [ $# -ne 1 ]; then
  echo "usage: scripts/set-owner.sh <github-user>" >&2
  exit 2
fi
OWNER=$1
# GitHub names: letters, digits and single hyphens, not at either end
if ! printf '%s\n' "$OWNER" | grep -Eq '^[A-Za-z0-9]([A-Za-z0-9-]{0,37}[A-Za-z0-9])?$' || [ "$OWNER" = OWNER ]; then
  echo "not a GitHub user name: $OWNER" >&2
  exit 2
fi

n=0
for f in $(git grep -l -F 'github.com/OWNER/' -- . ':!scripts/set-owner.sh'); do
  OWNER=$OWNER perl -pi -e 's{github\.com/OWNER/}{github.com/$ENV{OWNER}/}g' "$f"
  echo "changed: $f"
  n=$((n + 1))
done
if [ $n = 0 ]; then
  echo "no OWNER placeholder left: nothing to change"
else
  echo "$n file(s) now point at https://github.com/$OWNER/morse-rs"
fi
