// Testers got every build with "New test build." and nothing about what changed in it. The text now lives in one file per
// language, and `bun run mobile:release` tags nothing while it still tells the news of the release before.
import { expect, test } from "bun:test";
import { cpSync, mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { shArgv } from "./sh";

const NEWS = "apps/mobile/fastlane/metadata/android";

/** A clone on main whose last mobile release is 1.0.2. */
function repo() {
	const dir = mkdtempSync(join(tmpdir(), "mobile-release-"));
	const env = { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1", PATH: `${dirname(process.execPath)}:${process.env.PATH}` };
	const run = (cmd: string[], cwd = join(dir, "work")) => {
		const r = Bun.spawnSync(cmd, { cwd, env });
		return { code: r.exitCode, out: r.stdout.toString(), err: r.stderr.toString() };
	};
	const git = (...a: string[]) => {
		const r = run(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", ...a]);
		expect(r.code, `git ${a.join(" ")}: ${r.err}`).toBe(0);
	};
	const news = (locale: string, text: string) => {
		mkdirSync(join(dir, "work", NEWS, locale, "changelogs"), { recursive: true });
		writeFileSync(join(dir, "work", NEWS, locale, "changelogs/default.txt"), text);
	};
	const save = () => {
		git("add", "-A");
		git("commit", "-q", "-m", "x");
		git("push", "-q", "origin", "main");
	};
	mkdirSync(join(dir, "work/scripts"), { recursive: true });
	cpSync(join(import.meta.dir, "mobile-release.sh"), join(dir, "work/scripts/mobile-release.sh"));
	run(["git", "init", "-q", "--bare", join(dir, "origin.git")], dir);
	git("init", "-q", "-b", "main");
	git("remote", "add", "origin", join(dir, "origin.git"));
	news("en-US", "old");
	news("pt-BR", "velho");
	save();
	git("tag", "mobile-v1.0.2");
	const release = () => run(shArgv(join(dir, "work/scripts/mobile-release.sh"), "1.1.0", "--dry-run"));
	return { news, save, release };
}

test("a release whose text is still the last one's is refused, in either language", () => {
	const r = repo();
	r.news("en-US", "new");
	r.save();
	const o = r.release();
	expect(o.code).toBe(1);
	expect(o.err).toContain("pt-BR/changelogs/default.txt still says what was new in 1.0.2");
	expect(o.out).not.toContain("git tag");
});

test("a text over Google Play's 500 characters is refused; accents count as one", () => {
	const r = repo();
	r.news("en-US", "new");
	r.news("pt-BR", "ã".repeat(501));
	r.save();
	expect(r.release().err).toContain("more than 500 characters");
	r.news("pt-BR", "ã".repeat(500));
	r.save();
	const o = r.release();
	expect(o.code, o.err).toBe(0);
	expect(o.out).toContain("git tag -a mobile-v1.1.0");
});
