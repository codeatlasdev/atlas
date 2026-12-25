// Assert that a release package declares the runtime dependencies Atlas Desktop needs (#267, #265).
//
// Usage: bun scripts/linux-pkg-deps.ts <atlas_*.deb | atlas-*.rpm | codeatlas-atlas-bin-*.pkg.tar.zst>
//
// Reads what the package says with the format's own tool (dpkg-deb -f, rpm -qpR, pacman -Qip), splits it into
// package names (versions and alternatives dropped) and requires each one below by exact name: `gst-plugins-base`
// is not satisfied by `gst-plugins-base-libs`, which webkit2gtk already pulls in and which has no demuxers.
// Exit 0 when all are declared, 1 naming what is missing, 2 on a usage error. verify-linux runs it in each distro's
// container (where that distro's tool exists) before it installs the package.
import { statSync } from "node:fs";

/** What to ask the format's tool, and for each need the package names that satisfy it. */
function format(file: string): { query: string[]; line?: RegExp; required: [string, ...string[]][] } | null {
  const common: [string, ...string[]][] = [["ripgrep (project search)", "ripgrep"], ["git", "git"]];
  if (file.endsWith(".deb"))
    return {
      query: ["dpkg-deb", "-f", file, "Depends"],
      required: [
        ["WebKitGTK 4.1", "libwebkit2gtk-4.1-0"],
        ["GStreamer base plugins", "gstreamer1.0-plugins-base"],
        ["GStreamer good plugins", "gstreamer1.0-plugins-good"],
        ["tray library (dlopen'd at start)", "libayatana-appindicator3-1", "libappindicator3-1"],
        ...common,
      ],
    };
  if (file.endsWith(".rpm"))
    return {
      query: ["rpm", "-qpR", file],
      // Tauri's rpm requires sonames (`libwebkit2gtk-4.1.so.0()(64bit)`), which the distro's webkit2gtk4.1 provides.
      required: [
        ["WebKitGTK 4.1", "libwebkit2gtk-4.1.so.0", "webkit2gtk4.1"],
        ["GStreamer base plugins", "gstreamer1-plugins-base"],
        ["GStreamer good plugins", "gstreamer1-plugins-good"],
        ["tray library (dlopen'd at start)", "libayatana-appindicator3.so.1", "libayatana-appindicator-gtk3", "libappindicator-gtk3"],
        ...common,
      ],
    };
  if (file.includes(".pkg.tar."))
    return {
      query: ["pacman", "-Qip", file],
      line: /^Depends On/, // only the hard dependencies: `Optional Deps` is a different line
      required: [
        ["WebKitGTK 4.1", "webkit2gtk-4.1"],
        ["GStreamer base plugins", "gst-plugins-base"],
        ["GStreamer good plugins", "gst-plugins-good"],
        ["tray library (dlopen'd at start)", "libayatana-appindicator"],
        ...common,
      ],
    };
  return null;
}

const file = process.argv[2] ?? "";
if (!statSync(file, { throwIfNoEntry: false })?.isFile()) {
  console.error("usage: bun scripts/linux-pkg-deps.ts <package file>");
  process.exit(2);
}
const kind = format(file);
if (!kind) {
  console.error(`unknown package type: ${file}`);
  process.exit(2);
}
const p = Bun.spawnSync(kind.query, { stderr: "inherit" });
let raw = p.stdout.toString();
if (kind.line) raw = raw.split("\n").filter((l) => kind.line!.test(l)).join("\n");
else if (p.exitCode !== 0) process.exit(p.exitCode);

// Package names only: no `(>= 1.0)` / `>= 1.0`, no `a | b` alternatives glued together.
const names = raw.replace(/\([^)\n]*\)/g, "").replace(/[<>=]+[^ ,|\n]*/g, "").split(/[ ,|\t\n]+/).filter(Boolean);
console.log(`${file} declares:\n${names.map((n) => `  ${n}`).join("\n")}`);

let missing = 0;
for (const [label, ...accepted] of kind.required) {
  if (accepted.some((name) => names.includes(name))) console.log(`ok       ${label}`);
  else {
    console.log(`MISSING  ${label} (one of: ${accepted.join(", ")})`);
    missing = 1;
  }
}
process.exit(missing);
