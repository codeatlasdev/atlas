// mobile-check.ts: the native crate, the generated bindings, the translations, analyze and test of apps/mobile.
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { must, output, status, which } from "./lib/proc";
import { compareVersions } from "./toolchain-drift";

if (!which("flutter")) {
  console.log("ℹ Flutter not installed: skipping apps/mobile");
  process.exit(0);
}
const cwd = resolve(import.meta.dir, "..", "apps", "mobile");
const read = (p: string) => readFileSync(join(cwd, p), "utf8");

// One clear message instead of pub's "version solving failed" when the local SDK is behind the pin.
const want = /^ {2}flutter: *([0-9][0-9.]*)\r?$/m.exec(read("pubspec.yaml"))?.[1];
const have = /"frameworkVersion": *"([^"]*)"/.exec(output(["flutter", "--version", "--machine"], cwd))?.[1] ?? "";
if (want && (!have || compareVersions(have.split("-")[0]!, want) < 0)) {
  console.log(`✗ Flutter ${have} is older than the pinned ${want} (apps/mobile/pubspec.yaml). Run: flutter upgrade`);
  process.exit(1);
}

// Native crate: format check, clippy, and verify bindings are in sync.
// The generator must be the version native/Cargo.toml pins (another version writes different code, a
// false drift). In CI a missing or wrong generator fails: a skipped check let Rust/Dart drift pass.
if (which("cargo")) {
  must(["rustup", "run", "stable", "cargo", "fmt", "--manifest-path", "native/Cargo.toml", "--check"], { cwd });
  must(["rustup", "run", "stable", "cargo", "clippy", "--manifest-path", "native/Cargo.toml", "--", "-D", "warnings"], { cwd });
  const pin = /^flutter_rust_bridge = "=([0-9.]*)"\r?$/m.exec(read("native/Cargo.toml"))?.[1] ?? "";
  const got = output(["flutter_rust_bridge_codegen", "--version"], cwd).split(/\s+/).at(-1) ?? "";
  if (got === pin) {
    must(["flutter_rust_bridge_codegen", "generate"], { cwd });
    if (status(["git", "diff", "--exit-code", "lib/src/rust"], { cwd }) !== 0) {
      console.log("lib/src/rust is out of sync with api.rs — run flutter_rust_bridge_codegen generate");
      process.exit(1);
    }
  } else if (process.env.CI) {
    console.log(`✗ flutter_rust_bridge_codegen ${got || "missing"}, need ${pin} (native/Cargo.toml): the bindings check cannot run`);
    process.exit(1);
  } else {
    console.log(
      `ℹ bindings check skipped: flutter_rust_bridge_codegen ${got || "missing"}, need ${pin} (cargo install flutter_rust_bridge_codegen@${pin} --locked)`,
    );
  }
}

// The translations: the ARB files come from the one catalog (i18n/messages, the `mobile` surface) and `flutter pub get`
// turns them into lib/l10n/app_localizations.dart (pubspec `generate: true`). Nothing of it is committed.
must(["bun", "../../scripts/i18n/generate.ts", "--surface", "mobile"], { cwd });
must(["flutter", "pub", "get"], { cwd });
must(["flutter", "analyze", "--fatal-infos"], { cwd });
// Inside the heavy queue, only as many test processes as the share it gave this job.
const workers = process.env.ATLAS_HEAVY_WORKERS;
must(["flutter", "test", ...(workers ? ["-j", workers] : [])], { cwd });
