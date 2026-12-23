#!/usr/bin/env bash
# The "Menus and buttons work" step of CI's `desktop-linux` job, in a local container (ubuntu:24.04, WebKitGTK, the
# instance's own headless sway): the checkout is copied into a volume, built as the job builds it, and swept. The first
# round compiles everything; the next ones only what changed.
#
#   scripts/linux-sweep-local.sh [--out DIR] [--only REGEX] [--shards N]
#       report.md and screenshots in DIR/I/ per shard (default menu-sweep-out/, 3 shards: three instances side by side)
#   scripts/linux-sweep-local.sh --clean                      # removes the image and the volume it made
#
# Needs Docker. Nothing is installed on this machine and nothing is shown on its screen.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
name=atlas-linux-sweep
out=menu-sweep-out only=. shards=3
while [ $# -gt 0 ]; do
  case "$1" in
    --out) out="$2"; shift 2 ;;
    --only) only="$2"; shift 2 ;;
    --shards) shards="$2"; shift 2 ;;
    --clean) docker volume rm -f "$name" && docker image rm -f "$name"; exit ;;
    *) echo "usage: $0 [--out DIR] [--only REGEX] [--shards N] | --clean" >&2; exit 2 ;;
  esac
done

rust="$(sed -n 's/^channel = "\(.*\)"/\1/p' "$root/rust-toolchain.toml")"
bun="$(cat "$root/.bun-version")"
# The packages are the job's own list, read from the workflow.
packages="$(awk '/^  desktop-linux:/{f=1} f&&/packages:/{sub(/.*packages: */,""); print; exit}' "$root/.github/workflows/ci.yml")"

docker build -q -t "$name" - >/dev/null <<DOCKERFILE
FROM ubuntu:24.04
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    build-essential pkg-config git curl ca-certificates unzip rsync $packages && rm -rf /var/lib/apt/lists/*
RUN useradd -m runner && mkdir /work && chown runner /work
USER runner
ENV PATH=/home/runner/.cargo/bin:/home/runner/.bun/bin:\$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain $rust
RUN curl -fsSL https://bun.sh/install | bash -s bun-v$bun
DOCKERFILE

mkdir -p "$out"
out="$(cd "$out" && pwd)"
rm -rf "${out:?}"/[1-9]

docker run --rm --init --cpus 6 --memory 6g --shm-size 1g \
  -v "$root:/src:ro" -v "$name:/work" -v "$out:/out" -e ONLY="$only" -e SHARDS="$shards" "$name" bash -euc '
    # What git ignores (node_modules, target, build output) stays in the volume between rounds.
    rsync -a --delete --exclude=/.git --filter=":- .gitignore" /src/ /work/atlas/
    cd /work/atlas
    export CARGO_TARGET_DIR=/work/atlas/target CARGO_INCREMENTAL=0 BUN_INSTALL_CACHE_DIR=/work/bun-cache
    export CARGO_HOME=/work/cargo RUSTUP_HOME=/home/runner/.rustup
    t=$SECONDS
    # The CLI needs no frontend: it builds while the frontend does.
    cargo build --locked -q -p atlas-cli >/work/cli.log 2>&1 & cli=$!
    (cd apps/desktop && bun install --frozen-lockfile >/dev/null && bun run build >/work/frontend.log 2>&1) || { tail -30 /work/frontend.log; exit 1; }
    wait $cli || { cat /work/cli.log; exit 1; }
    cargo build --locked -q -p atlas-desktop --features tauri/custom-protocol 2>/work/desktop.log || { cat /work/desktop.log; exit 1; }
    echo "built in $((SECONDS - t)) s"
    t=$SECONDS
    rc=0 pids=()
    for i in $(seq "$SHARDS"); do
      ATLAS_BIN=/work/atlas/target/debug/atlas WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1 \
        bun scripts/desktop-menu-sweep.ts --start --out "/out/$i" --only "$ONLY" --shard "$i/$SHARDS" >"/out/$i.log" 2>&1 & pids+=($!)
    done
    for p in "${pids[@]}"; do wait "$p" || rc=1; done
    for i in $(seq "$SHARDS"); do sed "s/^/[$i] /" "/out/$i.log"; done
    echo "swept in $((SECONDS - t)) s"
    exit $rc
  '
