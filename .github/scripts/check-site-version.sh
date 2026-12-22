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

# Every version on the page sits in a <span data-gsecret-version>…</span>
found=$(grep -o 'data-gsecret-version>[^<]*<' "$site" | sed 's/^data-gsecret-version>//; s/<$//') || true
if [ -z "$found" ]; then
    echo "error: no data-gsecret-version marker in $site" >&2
    exit 1
fi

status=0
for v in $found; do
    if [ "$v" != "$cargo" ]; then
        echo "error: $site shows version $v, Cargo.toml has $cargo" >&2
        status=1
    fi
done
exit "$status"
