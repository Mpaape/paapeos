#!/usr/bin/env bash
# Prints the tag of the newest release of everything, v<version>; nothing when
# there is none. The release GitHub marks as the latest may be one of a single
# program, android-v<version> (ADR 59), which has none of the other files.
# A pre-release is not the newest of anything.
# Needs GH_TOKEN and GITHUB_REPOSITORY. usage: newest-full-release.sh
set -euo pipefail
gh release list --repo "$GITHUB_REPOSITORY" --exclude-drafts --exclude-pre-releases --limit 100 \
  --json tagName --jq '[.[].tagName | select(test("^v[0-9]"))] | first // empty'
