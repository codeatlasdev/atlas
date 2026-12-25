// bun run icons:dev: regenerate crates/atlas-desktop/icons-dev/ (the orange "Atlas Dev" app icon) from the
// release icon, so a dev build is never mistaken for the installed Atlas in the Dock, taskbar or launcher.
// Rerun whenever crates/atlas-desktop/icons/icon.png changes. Needs ImageMagick (magick) and the Tauri CLI.
import { copyFileSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { status } from "./lib/proc";

const cwd = resolve(import.meta.dir, "..", "crates", "atlas-desktop");
const tmp = mkdtempSync(join(tmpdir(), "atlas-icons-"));
const source = join(tmp, "src.png");
const out = join(tmp, "out");
let code = status(["magick", "icons/icon.png", "-modulate", "100,140,185", source], { cwd }); // hue → orange, a bit more saturated
if (code === 0) code = status(["cargo", "tauri", "icon", source, "-o", out], { cwd, quiet: true });
if (code === 0) {
  mkdirSync(join(cwd, "icons-dev"), { recursive: true });
  for (const f of ["32x32.png", "128x128.png", "128x128@2x.png", "icon.png", "icon.icns", "icon.ico"]) copyFileSync(join(out, f), join(cwd, "icons-dev", f));
  console.log("icons-dev/ regenerated");
}
rmSync(tmp, { recursive: true, force: true });
process.exit(code);
