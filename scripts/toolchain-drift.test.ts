// The weekly toolchain drift report (scripts/toolchain-drift.ts): which pinned toolchain is behind its latest stable,
// which of those are still inside the 7-day cooldown, and the one issue that says so. The parsers read what the
// upstreams really returned (recorded in scripts/fixtures/toolchain-drift); the pinned versions are read from the repo.
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  MARKER,
  TITLE,
  classify,
  compareVersions,
  crateMinorNote,
  issueBody,
  latestBun,
  latestCrate,
  latestFlutter,
  latestGo,
  latestRust,
  goReleaseDate,
  pinned,
  rustReleaseDate,
  sync,
  type Input,
  type Row,
} from "./toolchain-drift";

const root = join(import.meta.dir, "..");
const fixture = (f: string) => readFileSync(join(import.meta.dir, "fixtures/toolchain-drift", f), "utf8");
const now = new Date("2026-11-29T18:00:00Z");
const input = (over: Partial<Input> = {}) => ({
  name: "rust",
  pinned: "1.100.0",
  latest: "1.100.1",
  releasedAt: "2026-11-27T19:30:51Z",
  where: "rust-toolchain.toml",
  ...over,
});

describe("compareVersions", () => {
  test.each([
    ["1.100.1", "1.100.0", 1],
    ["1.100.0", "1.100.0", 0],
    ["1.27.4", "1.27.10", -1], // numbers, not strings
    ["2.13.0", "2.12.9", 1],
    ["1.27", "1.27.0", 0],
  ])("%s vs %s is %d", (a, b, want) => expect(Math.sign(compareVersions(a as string, b as string))).toBe(want as number));
});

describe("classify", () => {
  test("a pin equal to the latest is current", () => {
    expect(classify(input({ pinned: "1.100.1" }), now).status).toBe("current");
  });

  test("a pin ahead of the latest (a newer pre-release pinned on purpose) is current, never behind", () => {
    expect(classify(input({ pinned: "1.101.0" }), now).status).toBe("current");
  });

  test("a release 2 days old is behind and in cooldown until its 7th day", () => {
    const r = classify(input(), now);
    expect(r.status).toBe("cooldown");
    expect(r.bumpFrom).toBe("2026-12-04");
  });

  test("a release exactly 7 days old is out of cooldown, one hour short of it is not", () => {
    expect(classify(input({ releasedAt: "2026-11-22T18:00:00Z" }), now).status).toBe("behind");
    expect(classify(input({ releasedAt: "2026-11-22T19:00:00Z" }), now).status).toBe("cooldown");
  });

  test("a date-only release is read as midnight UTC", () => {
    expect(classify(input({ releasedAt: "2026-11-10" }), now).status).toBe("behind");
    expect(classify(input({ releasedAt: "2026-11-27" }), now).bumpFrom).toBe("2026-12-04");
  });

  test("an unknown release date is never offered for a bump", () => {
    const r = classify(input({ releasedAt: null }), now);
    expect(r.status).toBe("cooldown");
    expect(r.bumpFrom).toBeNull();
  });
});

describe("issueBody", () => {
  const rows = (...i: Input[]): Row[] => i.map((x) => classify(x, now));
  const go = input({ name: "go", pinned: "1.27.0", latest: "1.27.4", releasedAt: "2026-11-10", where: "services/push-relay/go.mod" });
  const rust = input();

  test("nothing behind is no issue at all", () => {
    expect(issueBody(rows(input({ pinned: "1.100.1" })))).toBeNull();
  });

  test("lists each toolchain behind with its release date, and says which to bump now and which wait", () => {
    const body = issueBody(rows(go, rust, input({ name: "flutter", pinned: "3.50.1", latest: "3.50.1", releasedAt: "2026-11-20" })))!;
    expect(body.startsWith(MARKER)).toBe(true);
    expect(body).toContain("| go | 1.27.0 | 1.27.4 | 2026-11-10 | `services/push-relay/go.mod` | bump now |");
    expect(body).toContain("| rust | 1.100.0 | 1.100.1 | 2026-11-27 | `rust-toolchain.toml` | in cooldown until 2026-12-04 |");
    expect(body).not.toContain("flutter");
  });

  test("a note (why a toolchain waits for another dependency) rides in the last column", () => {
    const body = issueBody(rows(input({ name: "tauri-cli", pinned: "2.12.6", latest: "2.13.0", releasedAt: "2026-11-01", note: "the tauri crate is 2.12" })))!;
    expect(body).toContain("| bump now: the tauri crate is 2.12 |");
  });

  test("the same input gives the same body (the issue is only edited when something changed)", () => {
    expect(issueBody(rows(go, rust))).toBe(issueBody(rows(go, rust)));
  });
});

describe("sync (one issue, updated in place)", () => {
  /** A gh that answers `issue list` with `open` and records every other call. */
  function fakeGh(open: { number: number; body: string }[]) {
    const calls: string[][] = [];
    const gh = async (...args: string[]) => {
      if (args[0] === "issue" && args[1] === "list") return JSON.stringify(open);
      calls.push(args);
      return "";
    };
    return { gh, calls };
  }
  const behind = [classify(input(), now)];
  const body = issueBody(behind)!;

  test("behind and no open issue: creates one, labelled dependencies", async () => {
    const { gh, calls } = fakeGh([]);
    await sync(behind, gh);
    expect(calls).toEqual([["issue", "create", "--title", TITLE, "--label", "dependencies", "--body", body]]);
  });

  test("an open issue of the workflow (found by its marker, not by title) is edited, never duplicated", async () => {
    const { gh, calls } = fakeGh([
      { number: 4, body: "someone else's issue labelled dependencies" },
      { number: 9, body: `${MARKER}\nold list` },
    ]);
    await sync(behind, gh);
    expect(calls).toEqual([["issue", "edit", "9", "--body", body]]);
  });

  test("an unchanged list touches nothing", async () => {
    const { gh, calls } = fakeGh([{ number: 9, body }]);
    await sync(behind, gh);
    expect(calls).toEqual([]);
  });

  test("two open copies (a race): the oldest is edited, the others are closed as duplicates", async () => {
    const { gh, calls } = fakeGh([
      { number: 12, body },
      { number: 9, body: `${MARKER}\nold` },
    ]);
    await sync(behind, gh);
    expect(calls[0]).toEqual(["issue", "edit", "9", "--body", body]);
    expect(calls[1].slice(0, 3)).toEqual(["issue", "close", "12"]);
    expect(calls).toHaveLength(2);
  });

  test("nothing behind closes the open issue with a comment, and does nothing when there is none", async () => {
    const current = [classify(input({ pinned: "1.100.1" }), now)];
    const open = fakeGh([{ number: 9, body }]);
    await sync(current, open.gh);
    expect(open.calls).toHaveLength(1);
    expect(open.calls[0].slice(0, 3)).toEqual(["issue", "close", "9"]);
    expect(open.calls[0]).toContain("--comment");

    const none = fakeGh([]);
    await sync(current, none.gh);
    expect(none.calls).toEqual([]);
  });
});

describe("what the upstreams return", () => {
  test("rust: the stable manifest names the version, the versioned manifest the release date", () => {
    expect(latestRust(fixture("rust-stable.toml"))).toBe("1.100.1");
    expect(rustReleaseDate(fixture("rust-1.100.1.toml"))).toBe("2026-11-27");
  });

  test("go: the first stable of the download list; the date is on the release history page", () => {
    expect(latestGo(fixture("go-dl.json"))).toBe("1.27.4");
    expect(goReleaseDate(fixture("go-release.html"), "1.27.4")).toBe("2026-11-10");
    expect(goReleaseDate(fixture("go-release.html"), "1.27.3")).toBe("2026-10-19");
    expect(goReleaseDate(fixture("go-release.html"), "1.99.0")).toBeNull();
  });

  test("flutter: the stable the current_release points at", () => {
    expect(latestFlutter(fixture("flutter-releases.json"))).toEqual({ version: "3.50.1", releasedAt: "2026-11-20T00:24:27.186534Z" });
  });

  test("crates.io: the newest version that is neither a pre-release nor yanked (3.0.0-alpha is listed first)", () => {
    expect(latestCrate(fixture("crates-tauri-cli.json"))).toEqual({ version: "2.13.0", releasedAt: "2026-11-28T13:33:43.226281Z" });
    const yanked = JSON.stringify({ versions: [{ num: "2.13.0", created_at: "2026-11-28T00:00:00Z", yanked: true }, { num: "2.12.6", created_at: "2026-11-18T00:00:00Z", yanked: false }] });
    expect(latestCrate(yanked).version).toBe("2.12.6");
  });
});

describe("bun", () => {
  test("GitHub's latest release: the version without the bun-v prefix and its publish date", () => {
    expect(latestBun(fixture("bun-latest.json"))).toEqual({ version: "1.5.0", releasedAt: "2026-12-18T22:02:22Z" });
  });
});

describe("tauri-cli follows the tauri crate's minor (scripts/setup.sh)", () => {
  test("same minor: no note; another minor: says why it waits", () => {
    expect(crateMinorNote("2.12.7", "2.12.9")).toBeUndefined();
    expect(crateMinorNote("2.12.7", "2.13.0")).toBe("waits for the tauri crate, which Cargo.lock has on 2.12.7");
  });
});

describe("the pins of this repo", () => {
  test("every pinned toolchain is read as a plain version, from the file that owns it", () => {
    const p = pinned(root);
    for (const [name, v] of Object.entries(p)) expect(v, name).toMatch(/^\d+\.\d+\.\d+$/);
    expect(Object.keys(p).sort()).toEqual(["bun", "flutter", "go", "rust", "tauri-cli"]);
    expect(p.rust).toBe(readFileSync(join(root, "rust-toolchain.toml"), "utf8").match(/^channel = "([^"]+)"/m)![1]);
  });

  // The copies that must say the same thing as the pin: Cargo's rust-version and the Go builder image carry the minor only.
  test("the minor copies agree with the pins", () => {
    const p = pinned(root);
    const minor = (v: string) => v.split(".").slice(0, 2).join(".");
    expect(readFileSync(join(root, "Cargo.toml"), "utf8")).toContain(`rust-version = "${minor(p.rust)}"`);
    expect(readFileSync(join(root, "services/push-relay/Dockerfile"), "utf8")).toContain(`FROM golang:${minor(p.go)}-`);
  });
});
