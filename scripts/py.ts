// py.ts: runs Python 3 with its arguments. On Windows `python3` is often the Microsoft Store stub, which exits
// without running anything, so each candidate is tried for real first.
import { status, which } from "./lib/proc";

/** The argv prefix of a Python 3.8+, or null. The Windows launcher first: there `python3` may be the Store stub or
 * an MSYS Python without pip. */
export function python(): string[] | null {
  for (const candidate of [["py", "-3"], ["python3"], ["python"]]) {
    const bin = which(candidate[0]!);
    if (!bin) continue;
    const p = Bun.spawnSync([bin, ...candidate.slice(1), "-c", "import sys; sys.exit(sys.version_info < (3, 8))"], {
      stdout: "ignore",
      stderr: "ignore",
    });
    if (p.exitCode === 0) return candidate;
  }
  return null;
}

if (import.meta.main) {
  const py = python();
  if (!py) {
    console.error("✗ Python 3.8+ not found (https://www.python.org/downloads/)");
    process.exit(1);
  }
  process.exit(status([...py, ...process.argv.slice(2)]));
}
