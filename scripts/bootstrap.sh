#!/bin/sh
# Retired: the installer is https://atlas.codeatlas.com.br/install.sh. This stays for whoever has the old command
# (`bash <(curl -fsSL .../scripts/bootstrap.sh)` or `curl ... | bash`) and hands over to it, arguments and
# environment (ATLAS_CHANNEL, ATLAS_NO_DESKTOP=1) included.
main() {
  url="https://atlas.codeatlas.com.br/install.sh"
  tmp="$(mktemp)" || exit 1
  trap 'rm -f "$tmp"' EXIT HUP INT TERM
  # To a file first: a failed or cut download must not run, and stdin stays what the caller had.
  curl -fsSL --proto '=https' --tlsv1.2 -o "$tmp" "$url" || {
    printf '  x could not download %s. Check the network, then run: curl -fsSL %s | sh\n' "$url" "$url" >&2
    exit 1
  }
  printf '  bootstrap.sh is retired; running %s\n' "$url"
  sh "$tmp" "$@"
}
main "$@"
