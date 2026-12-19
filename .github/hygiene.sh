#!/usr/bin/env bash
# Checks the commits of a branch against the repository rules.
# CI runs it on every pull request; run it yourself before pushing:
#   BASE=origin/main .github/hygiene.sh
set -uo pipefail

WANT="${WANT:-242962393+YoussTech-Gn@users.noreply.github.com}"
WEB_FLOW="noreply@github.com"   # committer when the owner edits or merges in the browser
BASE="${BASE:?set BASE to the commit the branch starts from}"
BRANCH="${BRANCH:-$(git rev-parse --abbrev-ref HEAD)}"
git rev-parse --verify --quiet "$BASE^{commit}" >/dev/null \
  || { echo "::error::BASE '$BASE' is not a commit here (fetch it first)"; exit 1; }

branch_types='feat|fix|test|docs|refactor|chore'                        # as in CONTRIBUTING.md
types='feat|fix|test|docs|refactor|chore|ci|build|perf|style|revert'   # commit subjects
trailers='^(co-authored-by|signed-off-by|generated-by|assisted-by|made-with|claude-session):'
errors=0
err() { echo "::error::$*"; errors=$((errors + 1)); }

if ! echo "$BRANCH" | grep -Eq "^($branch_types)/[a-z0-9][a-z0-9-]*$"; then
  err "branch '$BRANCH' must be <type>/<topic>, lowercase, no tool or person names. Fix: git branch -m <type>/<topic>"
fi

if [ -n "$(git rev-list --merges "$BASE"..HEAD)" ]; then
  err "merge commits found. Fix: git rebase $BASE"
fi

for c in $(git rev-list --reverse "$BASE"..HEAD); do
  short=$(git rev-parse --short "$c")
  ae=$(git log -1 --format=%ae "$c")
  ce=$(git log -1 --format=%ce "$c")
  subject=$(git log -1 --format=%s "$c")
  body=$(git log -1 --format=%b "$c")

  [ "$ae" = "$WANT" ] || err "$short author is '$ae', expected '$WANT'"
  [ "$ce" = "$WANT" ] || [ "$ce" = "$WEB_FLOW" ] || err "$short committer is '$ce', expected '$WANT'"

  if ! echo "$subject" | grep -Eq "^($types)(\([a-z0-9-]+\))?!?: .+"; then
    err "$short subject '$subject' is not a Conventional Commit"
  fi
  [ "${#subject}" -le 72 ] || err "$short subject is ${#subject} characters, limit 72"

  if echo "$body" | grep -Eiq "$trailers|generated with"; then
    err "$short message has a trailer or generator line: $(echo "$body" | grep -Ei "$trailers|generated with" | head -1)"
  fi
done

if [ "$errors" -gt 0 ]; then
  echo
  echo "$errors problem(s). To reset author and committer on every commit of this branch:"
  echo "  git config user.name YoussTech-Gn && git config user.email $WANT"
  echo "  git rebase $BASE --exec 'git commit --amend --no-edit --reset-author'"
  echo "Then edit messages if needed and push again to the same branch (do not open a new pull request)."
  exit 1
fi
echo "hygiene: $(git rev-list --count "$BASE"..HEAD) commit(s) on '$BRANCH' pass."
