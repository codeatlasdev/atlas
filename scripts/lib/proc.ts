// Running tools from the repo's scripts, the same on every OS: argv, never a shell. `Bun.which` finds `.exe`/`.bat`/`.cmd`
// on Windows, which a bare name passed to spawn does not.

/** The path of a tool on PATH, or null. */
export const which = (tool: string): string | null => Bun.which(tool, { PATH: process.env.PATH });

/** Runs a command on this terminal and returns its exit code. A tool that is not installed is 127. */
export function status(cmd: string[], opts: { cwd?: string; env?: Record<string, string>; quiet?: boolean } = {}): number {
  const bin = which(cmd[0]!) ?? cmd[0]!;
  const out = opts.quiet ? "ignore" : "inherit";
  try {
    const p = Bun.spawnSync([bin, ...cmd.slice(1)], {
      cwd: opts.cwd,
      env: { ...process.env, ...opts.env },
      stdio: ["inherit", out, out],
    });
    return p.exitCode ?? 1; // killed by a signal
  } catch (e) {
    console.error(`cannot run ${cmd[0]}: ${e instanceof Error ? e.message : String(e)}`);
    return 127;
  }
}

/** `status`, ending this process with the tool's code when it fails. */
export function must(cmd: string[], opts: Parameters<typeof status>[1] = {}): void {
  const code = status(cmd, opts);
  if (code !== 0) process.exit(code);
}

/** Stdout of a command, trimmed; "" when it fails or is not installed. Its stderr is dropped. */
export function output(cmd: string[], cwd?: string): string {
  const bin = which(cmd[0]!);
  if (!bin) return "";
  const p = Bun.spawnSync([bin, ...cmd.slice(1)], { cwd, env: process.env, stderr: "ignore" });
  return p.exitCode === 0 ? p.stdout.toString().trim() : "";
}
