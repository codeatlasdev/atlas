#!/usr/bin/env bash
# The macOS binaries of a release, compiled and stripped but NOT signed: atlas, atlas-desktop, their .dSYM bundles and the
# CLI's SBOM, in one archive that names the commit. The one recipe of both places that compile them: CircleCI's Apple
# silicon machine (.circleci/config.yml) and, when it delivers nothing, release.yml's `build` job on GitHub's.
# It needs no secret. Signing, notarizing and packing happen in release.yml only.
# Usage: scripts/release-mac-build.sh OUT_DIR      writes OUT_DIR/atlas-macos-unsigned.tgz
set -euo pipefail
OUT=${1:?usage: scripts/release-mac-build.sh OUT_DIR}
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
cd "$(dirname "$0")/.."

T=aarch64-apple-darwin
R=target/$T/release
# Embedded timestamps are the commit's time, wherever and whenever this runs.
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)}"
# The debug info goes to a .dSYM next to each binary, not into the shipped file (#318).
export CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO=packed

bun scripts/release-tools.ts cargo-tauri cargo-cyclonedx
cargo build --release --locked --target "$T" -p atlas-cli

# CycloneDX SBOM of the CLI's dependency tree. It writes one file per workspace member; keep the CLI's, drop the rest.
cargo cyclonedx --manifest-path crates/atlas-cli/Cargo.toml --format json --target "$T" --override-filename atlas-cli-sbom
mv crates/atlas-cli/atlas-cli-sbom.json "$R/sbom.cdx.json"
rm -f crates/*/atlas-cli-sbom.json

(cd apps/desktop && bun install --frozen-lockfile)
(cd crates/atlas-desktop && cargo tauri build --target "$T" --no-bundle --ci)

# The shipped binaries carry no debug info (#318). Taken out BEFORE the app bundle is packed, so the .app, the .dmg and the
# CLI tarball all hold the stripped copy. `strip -S` keeps the symbol names and the Mach-O UUID the .dSYM is matched by.
for b in atlas atlas-desktop; do
  echo "before: $(wc -c < "$R/$b") bytes $R/$b"
  strip -S "$R/$b"
done
bun scripts/symbols.ts verify-stripped "$R/atlas" "$R/atlas-desktop"
bun scripts/symbols.ts verify-dsym "$R/atlas" "$R/atlas-desktop"

git rev-parse HEAD > "$R/COMMIT"
# -h: cargo leaves each .dSYM as a link into its build directory, and the archive must hold what it points at.
(cd "$R" && tar czhf "$OUT/atlas-macos-unsigned.tgz" COMMIT sbom.cdx.json atlas atlas-desktop atlas.dSYM atlas-desktop.dSYM)
ls -l "$OUT/atlas-macos-unsigned.tgz"
