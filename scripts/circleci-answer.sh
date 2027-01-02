#!/usr/bin/env bash
# For a job of GitHub Actions: did CircleCI's macOS job JOB pass on this commit? Writes `answer` to $GITHUB_OUTPUT:
# passed, failed (and this step fails) or none, and then the workflow's own macOS job runs on GitHub's Mac.
# Usage: scripts/circleci-answer.sh JOB SHA GRACE_SECONDS
set -euo pipefail
code=0
why=$(bun "$(dirname "$0")/circleci-mac.ts" "$2" --job "$1" --grace "$3" --minutes 75) || code=$?
case $code in
  0) answer=passed level=notice ;;
  1) answer=failed level=error ;;
  *) answer=none level=notice code=0 ;;
esac
echo "answer=$answer" >> "$GITHUB_OUTPUT"
[ "$answer" = none ] && why="it runs on GitHub's Mac: ${why:-CircleCI could not be asked}"
echo "::$level title=$1 on CircleCI::$why"
exit "$code"
