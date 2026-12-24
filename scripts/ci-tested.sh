#!/usr/bin/env bash
# ci-tested.sh — prints `true` when <sha>, a push to main or release/*, was already tested: the merge queue's CI
# run passed on that commit, or (a branch without a queue) it has exactly the tree of a merged pull request head
# whose CI run passed. Then the push needs no second test run: the ruleset requires
# the branch to be up to date, so the squash commit's tree is the tree CI already tested.
# Anything else prints `false` and the full CI runs: no PR, a tree that differs (merged while behind,
# a direct push), no green run, or any API error. It never fails the job.
# Usage: scripts/ci-tested.sh <owner/repo> <sha>     (GH overrides the gh binary, for tests)
set -uo pipefail

repo="${1:?owner/repo}"; sha="${2:?sha}"
gh="${GH:-gh}"
branch="${GITHUB_REF_NAME:-main}"

runs_at() { # <sha> <event>: does ci.yml have a successful run of that event on exactly that commit
  local n
  n="$("$gh" api "repos/$repo/actions/workflows/ci.yml/runs?head_sha=$1&event=$2&status=success" --jq .total_count)" || return 1
  [[ $n =~ ^[0-9]+$ ]] && ((n > 0))
}

tested() {
  local tree head head_tree queue
  # The merge queue ran the full CI on this very commit before it landed.
  runs_at "$sha" merge_group && return 0
  # With a queue on the branch, a pull request run leaves macOS out (ci-mac.sh): only the queue's run counts.
  queue="$("$gh" api "repos/$repo/rules/branches/$branch" --jq '[.[] | select(.type == "merge_queue")] | length')" || return 1
  [[ $queue == 0 ]] || return 1
  tree="$("$gh" api "repos/$repo/git/commits/$sha" --jq .tree.sha)" || return 1
  head="$("$gh" api "repos/$repo/commits/$sha/pulls" --jq '[.[] | select(.merged_at != null)][0].head.sha // empty')" || return 1
  [[ -n $head ]] || return 1
  head_tree="$("$gh" api "repos/$repo/git/commits/$head" --jq .tree.sha)" || return 1
  [[ -n $tree && $tree == "$head_tree" ]] || return 1
  runs_at "$head" pull_request
}

if tested; then echo true; else echo false; fi
