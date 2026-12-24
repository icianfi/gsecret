#!/bin/sh
# Tests bump-version.sh on a throwaway git repository that holds a copy of every
# file it edits, so the real tree is never touched.
set -eu

root=$(git rev-parse --show-toplevel)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
repo="$work/repo"
failures=0

files="Cargo.toml Cargo.lock CHANGELOG.md README.md docs/usage.md site/index.html
.github/scripts/bump-version.sh .github/scripts/check-site-version.sh
.github/scripts/release-notes.sh"

git_q() { git -C "$repo" -c user.name=test -c user.email=test@example.invalid "$@"; }

setup() {
    rm -rf "$repo"
    mkdir -p "$repo/docs" "$repo/site" "$repo/.github/scripts"
    for f in $files; do cp "$root/$f" "$repo/$f"; done
    # Every case starts from an empty [Unreleased], whatever the real one holds
    awk '/^## \[Unreleased\]$/ { print; print ""; skip = 1; next }
         skip && /^## \[/ { skip = 0 } !skip { print }' \
        "$repo/CHANGELOG.md" > "$work/c" && mv "$work/c" "$repo/CHANGELOG.md"
    git init -q "$repo"
    commit
}

commit() { git_q add -A && git_q commit -q -m test; }

# Gives [Unreleased] one entry, as a release pull request always has
add_entry() {
    awk '{ print } /^## \[Unreleased\]$/ { print ""; print "### Fixed"; print ""; print "- " e } ' \
        e="$1" "$repo/CHANGELOG.md" > "$work/c" && mv "$work/c" "$repo/CHANGELOG.md"
    commit
}

bump() { (cd "$repo" && sh .github/scripts/bump-version.sh "$@"); }
version() { grep -m1 '^version' "$repo/Cargo.toml" | cut -d'"' -f2; }

pass() { echo "ok   $1"; }
fail() { echo "FAIL $1" >&2; failures=$((failures + 1)); }
check() {
    name=$1; shift
    if "$@" > /dev/null 2>&1; then pass "$name"; else fail "$name"; fi
}

# A refused bump must leave every file as it was
refused() {
    name=$1; shift
    if bump "$@" > /dev/null 2>&1; then fail "$name: accepted"; return; fi
    if [ -n "$(git -C "$repo" status --porcelain)" ]; then fail "$name: changed files"; return; fi
    pass "$name"
}

next_patch() { echo "$1" | awk -F. '{ print $1 "." $2 "." $3 + 1 }'; }

# --- a normal bump ---------------------------------------------------------------
setup
add_entry "A bug was fixed."
cur=$(version)
new=$(next_patch "$cur")
today=$(date +%Y-%m-%d)
lock_version() { awk '$0 == "name = \"gsecret\"" { getline; print; exit }' "$repo/Cargo.lock"; }
lock_lines() { git -C "$repo" diff --numstat Cargo.lock | cut -f1,2; }
changelog_head() { awk '/^## \[Unreleased\]$/ { on = 1 } on && n++ < 7' "$repo/CHANGELOG.md"; }
site_ok() { (cd "$repo" && sh .github/scripts/check-site-version.sh); }
notes() { sh "$repo/.github/scripts/release-notes.sh" "$1" < "$repo/CHANGELOG.md"; }
if bump "$new" > /dev/null; then
    check "Cargo.toml" [ "$(version)" = "$new" ]
    check "Cargo.lock" [ "$(lock_version)" = "version = \"$new\"" ]
    check "Cargo.lock changes one line" [ "$(lock_lines)" = "$(printf '1\t1')" ]
    check "site markers" site_ok
    check "README.md" grep -q -- "--version v$new " "$repo/README.md"
    check "docs/usage.md" grep -qx "VERSION=v$new" "$repo/docs/usage.md"
    expected=$(printf '## [Unreleased]\n\n## [%s] - %s\n\n### Fixed\n\n- A bug was fixed.' "$new" "$today")
    check "CHANGELOG.md" [ "$(changelog_head)" = "$expected" ]
    check "release notes" [ "$(notes "$new")" != "" ]
else
    fail "bump to $new refused"
fi

# --- refusals ----------------------------------------------------------------------
setup
add_entry "Something."
cur=$(version)
refused "two-part version" 1.2
refused "leading v" "v$(next_patch "$cur")"
refused "leading zero" "0$(next_patch "$cur")"
refused "no argument"
refused "same version" "$cur"
refused "lower version" 0.0.1
echo "dirt" >> "$repo/README.md"
if bump "$(next_patch "$cur")" > /dev/null 2>&1; then fail "dirty tree: accepted"; else pass "dirty tree"; fi
git -C "$repo" checkout -q -- README.md

setup
refused "empty Unreleased" "$(next_patch "$(version)")"

# --- numeric comparison, and a dependency that shares the old version -------------
setup
add_entry "First."
bump 0.9.3 > /dev/null
commit
printf '\n[[package]]\nname = "zz-dependency"\nversion = "0.9.3"\n' >> "$repo/Cargo.lock"
add_entry "Second."
if bump 0.10.0 > /dev/null; then
    check "0.9.3 -> 0.10.0" [ "$(version)" = 0.10.0 ]
    check "dependency with the old version untouched" [ "$(tail -1 "$repo/Cargo.lock")" = 'version = "0.9.3"' ]
else
    fail "0.9.3 -> 0.10.0 refused"
fi

[ "$failures" -eq 0 ] || { echo "$failures failure(s)" >&2; exit 1; }
echo "all passed"
