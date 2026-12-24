#!/usr/bin/env bash
# ci-mac.sh — prints `false` when this ci.yml run may leave macOS to the merge queue: a pull request run, whose base
# branch has a merge queue, without the label `ci: macos`. Everything else prints `true`, any API error included:
# macOS is only skipped when the queue is sure to run it. The label is read now, so a rerun picks it up.
# Usage: scripts/ci-mac.sh <owner/repo> <event> <base-branch> [<pr>]     (GH overrides the gh binary, for tests)
set -uo pipefail

repo="${1:?owner/repo}"; event="${2:?event}"; base="${3:?base branch}"; pr="${4:-}"
gh="${GH:-gh}"

queued_later() {
  local queue labelled
  [[ $event == pull_request && -n $pr ]] || return 1
  queue="$("$gh" api "repos/$repo/rules/branches/$base" --jq '[.[] | select(.type == "merge_queue")] | length')" || return 1
  [[ $queue =~ ^[1-9] ]] || return 1
  labelled="$("$gh" api "repos/$repo/issues/$pr" --jq '[.labels[] | select(.name == "ci: macos")] | length')" || return 1
  [[ $labelled == 0 ]]
}

if queued_later; then echo false; else echo true; fi
