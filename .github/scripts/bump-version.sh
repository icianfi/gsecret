#!/bin/sh
# Prepare a release pull request for version X.Y.Z: set it in Cargo.toml,
# Cargo.lock, the landing page, the README and the usage guide, and move the
# `## [Unreleased]` entries under `## [X.Y.Z] - <today>`. It commits nothing.
# Merging that pull request into main is what publishes the release.
#
# Everything is checked before the first file is written, so a refusal leaves
# the tree as it was.
set -eu

die() { echo "error: $*" >&2; exit 1; }

new="${1:-}"
echo "$new" | grep -Eqx '(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)' \
    || die "usage: bump-version.sh X.Y.Z (got '$new')"

cd "$(git rev-parse --show-toplevel)"
[ -z "$(git status --porcelain)" ] || die "the working tree has uncommitted changes"

cur=$(grep -m1 '^version = ' Cargo.toml | cut -d'"' -f2)
greater=$(awk -v a="$new" -v b="$cur" 'BEGIN {
    split(a, x, "."); split(b, y, ".")
    for (i = 1; i <= 3; i++) {
        if (x[i] + 0 > y[i] + 0) { print 1; exit }
        if (x[i] + 0 < y[i] + 0) { print 0; exit }
    }
    print 0
}')
[ "$greater" = 1 ] || die "$new is not greater than the current version $cur"

awk '/^## \[Unreleased\]$/ { on = 1; next } on && /^## \[/ { exit } on && NF { n = 1 }
     END { exit n ? 0 : 1 }' CHANGELOG.md \
    || die "CHANGELOG.md has nothing under ## [Unreleased]; write the entries first"

# Every place must hold the current version now, or the edit below would miss it
dots=$(printf '%s' "$cur" | sed 's/\./\\./g')
awk -v v="version = \"$cur\"" '$0 == "name = \"gsecret\"" { getline; found = ($0 == v); exit }
     END { exit found ? 0 : 1 }' Cargo.lock || die "Cargo.lock does not have gsecret $cur"
sh .github/scripts/check-site-version.sh > /dev/null || die "site/index.html is not on $cur"
grep -q -- "--version v$dots " README.md || die "README.md has no '--version v$cur' example"
grep -qx "VERSION=v$dots" docs/usage.md || die "docs/usage.md has no 'VERSION=v$cur' line"

# Writes through a temporary file: `sed -i` takes different arguments on macOS
rewrite() {
    f=$1; shift
    "$@" < "$f" > "$f.tmp"
    mv "$f.tmp" "$f"
}

# The single-quoted arguments below are awk programs: $0 is awk's, not the shell's
# shellcheck disable=SC2016
rewrite Cargo.toml awk -v c="version = \"$cur\"" -v n="version = \"$new\"" \
    '!done && $0 == c { print n; done = 1; next } { print }'
# shellcheck disable=SC2016
rewrite Cargo.lock awk -v c="version = \"$cur\"" -v n="version = \"$new\"" \
    '$0 == "name = \"gsecret\"" { pkg = 1; print; next }
     pkg && $0 == c { print n; pkg = 0; next }
     /^$/ { pkg = 0 } { print }'
rewrite site/index.html sed "s/data-gsecret-version>$dots</data-gsecret-version>$new</g"
rewrite README.md sed "s/--version v$dots /--version v$new /"
rewrite docs/usage.md sed "s/^VERSION=v$dots\$/VERSION=v$new/"
rewrite CHANGELOG.md awk -v h="## [$new] - $(date +%Y-%m-%d)" \
    '{ print } /^## \[Unreleased\]$/ { print ""; print h }'

sh .github/scripts/check-site-version.sh > /dev/null
sh .github/scripts/release-notes.sh "$new" < CHANGELOG.md > /dev/null

echo "Version $cur -> $new. Review the diff, then commit 'chore(release): $new' and open"
echo "a pull request; merging it into main publishes the release."
