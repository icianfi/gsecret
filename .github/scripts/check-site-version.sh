#!/bin/sh
# Fails when the landing page shows a version other than the one in Cargo.toml.
#
# The page is hand-written and the version on it is bumped by hand in the
# release pull request, so a forgotten bump would advertise a release that is
# not the latest. CI runs this, and release.yml runs CI before it builds.
#
# Usage: sh .github/scripts/check-site-version.sh [SITE_FILE]
# Run from the repository root; SITE_FILE defaults to site/index.html.
set -eu

site=${1:-site/index.html}

cargo=$(sed -n 's/^version = "\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)
if [ -z "$cargo" ]; then
    echo "error: no version in Cargo.toml" >&2
    exit 1
fi

# Every version on the page sits in an element with a data-gsecret-version
# attribute, wherever the attribute falls in the tag. One line per marker: "="
# and its text, so an empty marker still leaves a line
found=$(grep -o '<[^>]*[[:space:]]data-gsecret-version\([[:space:]=][^>]*\)\{0,1\}>[^<]*' "$site" \
    | sed 's/^<[^>]*>/=/') || true
if [ -z "$found" ]; then
    echo "error: no data-gsecret-version marker in $site" >&2
    exit 1
fi

status=0
while IFS= read -r v; do
    v=${v#=}
    if [ -z "$v" ]; then
        echo "error: $site has an empty data-gsecret-version marker" >&2
        status=1
    elif [ "$v" != "$cargo" ]; then
        echo "error: $site shows version $v, Cargo.toml has $cargo" >&2
        status=1
    fi
done <<EOF
$found
EOF
exit "$status"
