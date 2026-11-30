#!/usr/bin/env bash
# Wraps the notes part of a cargo-dist GitHub Release in communique's markers, so
# `communique generate --preserve-sections` replaces only the notes and keeps dist's
# install instructions and download table.
#
# dist writes the CHANGELOG.md section for the version (if any), then
# `## Install <app> <version>` and `## Download <app> <version>`. Everything above
# the first of those headings becomes the managed section.
#
# Usage: scripts/mark-release-notes.sh <tag>

set -euo pipefail

tag="${1:?usage: $0 <tag>}"
body="$(mktemp)"
marked="$(mktemp)"
trap 'rm -f "$body" "$marked"' EXIT

gh release view "$tag" --json body --jq .body > "$body"
if grep -qF '<!-- communique:start -->' "$body"; then
    echo "$tag already has communique markers"
    exit 0
fi

awk '
    BEGIN { print "<!-- communique:start -->" }
    !done && /^## (Install|Download) / { print "<!-- communique:end -->"; print ""; done = 1 }
    { print }
    END { if (!done) print "<!-- communique:end -->" }
' "$body" > "$marked"

gh release edit "$tag" --notes-file "$marked"
echo "Marked the release notes of $tag for communique"
