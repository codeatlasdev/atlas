#!/usr/bin/env bash
# What CI runs on a Mac, for CircleCI's machine (.circleci/config.yml). GitHub's own Mac runs the same commands from
# ci.yml and mobile-release.yml when CircleCI has no answer; scripts/circleci-mac.test.ts keeps the two in step.
# No secret is read and nothing is uploaded.
# Usage: scripts/mac-ci.sh rust|gallery|ios      needs Rust and Bun on the PATH; `ios` also Flutter
set -euo pipefail
cd "$(dirname "$0")/.."

rust() {
  # A test that cannot run here fails instead of passing unseen (ci.yml `rust-macos` says what each one is for).
  export ATLAS_REQUIRE_LOCALE=1 ATLAS_REQUIRE_IPV6=1 ATLAS_REQUIRE_BROWSERS=1 CARGO_INCREMENTAL=0
  # macOS gives a shell 256 open files, GitHub's runner many more: tests that open hundreds of connections failed here.
  ulimit -Sn 10240
  bun scripts/browser.ts
  local before after
  before=$(registered)
  cargo clippy --workspace --all-targets --locked -- -D warnings
  cargo nextest run --workspace --locked --profile ci
  cargo test --workspace --locked --doc
  after=$(registered)
  echo "Atlas.app registrations: $before before, $after after"
  test "$after" = "$before"
}

# A test must not change the machine it runs on: an install test once registered a fake Atlas.app per run (#1462).
registered() {
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -dump | grep -c '^path:.*/Atlas\.app (' || true
}

gallery() {
  cd apps/desktop
  bun install --frozen-lockfile
  # One run with a page per core but one, instead of ci.yml's four machines: the whole machine is paid by the minute.
  GALLERY_PARALLEL=$(($(sysctl -n hw.ncpu) - 1)) bun run ui:check
}

ios() {
  rustup target add aarch64-apple-ios
  cd apps/mobile
  # The image has several Rubies under rbenv; `.ruby-version` names only the series.
  RBENV_VERSION=$(rbenv versions --bare | grep "^$(cat .ruby-version)\." | sort -V | tail -1)
  export RBENV_VERSION FASTLANE_XCODEBUILD_SETTINGS_TIMEOUT=60 FASTLANE_XCODEBUILD_SETTINGS_RETRIES=3
  eval "$(rbenv init - bash)"
  ruby --version
  bundle install
  bundle exec fastlane ios_rehearse
}

case "${1:-}" in
  rust | gallery | ios) "$1" ;;
  *)
    echo "usage: scripts/mac-ci.sh rust|gallery|ios" >&2
    exit 2
    ;;
esac
