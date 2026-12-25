import { afterEach, expect, test } from "bun:test";
import { output } from "./proc.ts";

afterEach(() => {
  delete process.env.ATLAS_PROC_TEST;
});

// Bun gives a child the environment this process started with. The headless scripts set SWAYSOCK after they start, and
// `swaymsg` without it saw no window: the Linux launch check failed on an app that was open.
test("output runs the tool with what this process set in its environment since it started", () => {
  process.env.ATLAS_PROC_TEST = "set-later";
  expect(output([process.execPath, "-e", "console.log(process.env.ATLAS_PROC_TEST)"])).toBe("set-later");
});
