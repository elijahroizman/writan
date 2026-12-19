#!/usr/bin/env bash
# Keeps an unfinished nightly out of sight. Prints "finished" for a nightly that is public with its
# latest.json, which the Nightly workflow uploads last, after checking every platform's files are
# on the release. Prints "draft" otherwise, after making the release a draft again if it was public.
# A nightly can go public unfinished from outside the workflow, as v1.2.0-nightly-2026-12-16-0138
# did with no Linux packages, and install.sh and the updaters would offer it.
#
# Making it a draft again also deletes its tag: a draft has no tag, so a nightly that never
# finishes doesn't become where the next one's list of changes starts (scripts/nightly.mjs).
# Publishing it later tags its commit again. A draft's latest.json, left by an attempt whose
# publish failed, goes too, so latest.json only ever marks a finished nightly.
#
# Usage: GH_TOKEN=... GITHUB_REPOSITORY=owner/repo scripts/hide-unfinished-nightly.sh <release-id>
set -euo pipefail

if [ "$#" -ne 1 ]; then
  echo "usage: $0 <release-id>" >&2
  exit 2
fi
repo="$GITHUB_REPOSITORY"
release="$(gh api "repos/$repo/releases/$1")"
tag="$(jq -r .tag_name <<< "$release")"
marker='[.assets[] | select(.name == "latest.json")]'

if jq -e "(.draft | not) and any($marker[]; .state == \"uploaded\" and .size > 0)" <<< "$release" > /dev/null; then
  echo finished
  exit 0
fi
if ! jq -e .draft <<< "$release" > /dev/null; then
  echo "::warning::$tag went public unfinished; making it a draft again." >&2
  gh api -X PATCH "repos/$repo/releases/$1" -F draft=true --silent
  if gh api "repos/$repo/git/ref/tags/$tag" --silent 2> /dev/null; then
    gh api -X DELETE "repos/$repo/git/refs/tags/$tag" --silent
  fi
fi
for id in $(jq -r "$marker[].id" <<< "$release"); do
  gh api -X DELETE "repos/$repo/releases/assets/$id" --silent
done
echo draft
