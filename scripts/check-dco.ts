// check-dco.ts: every commit in <base>..<head> must carry a Signed-off-by trailer
// (https://developercertificate.org/) and be authored and committed by a real identity: a placeholder (an e-mail on a
// domain reserved for examples or a machine's own host name, or a template name) cannot be credited or reached.
// Incident (1.5.0-alpha.26): two commits by "First User <first@example.com>", signed off with the same placeholder,
// passed this check. Merge commits and the bots listed below are exempt.
// Usage: bun scripts/check-dco.ts <base-sha> <head-sha>
import type { Signoff } from "./pr-closes";

const PLACEHOLDER_EMAIL =
  /@(([^@]+\.)?example\.(com|org|net)|.+\.(example|test|invalid|localhost|local|localdomain)|localhost)$/;
const PLACEHOLDER_NAME = /^(your[ _-]?name|first[ _-]?user|test[ _-]?user|example[ _-]?user|user[ _-]?name)$/;
/** A name or e-mail nobody can be found by: RFC 2606/6761 example and test domains, git's guessed user@host.local,
 * localhost, and the names templates and tutorials fill in. */
export const placeholder = (s: Signoff): boolean =>
  PLACEHOLDER_EMAIL.test(s.email.toLowerCase()) || PLACEHOLDER_NAME.test(s.name.toLowerCase());

if (import.meta.main) {
  const [base, head] = process.argv.slice(2);
  if (!base || !head) {
    console.error("usage: bun scripts/check-dco.ts <base-sha> <head-sha>");
    process.exit(1);
  }
  // One git for the whole range; NUL ends every field, and no commit message can hold one.
  const log = Bun.spawnSync(["git", "log", "--no-merges", "-z", "--format=%h%x00%s%x00%an%x00%ae%x00%cn%x00%ce%x00%B", `${base}..${head}`], {
    stderr: "inherit",
  });
  if (log.exitCode !== 0) {
    console.error(`::error::DCO: git cannot list ${base}..${head}, so no commit was checked`);
    process.exit(1);
  }
  const fields = log.stdout.toString().split("\0");
  let fail = false;
  for (let i = 0; i + 6 < fields.length; i += 7) {
    const [sha, subject, an, ae, cn, ce, body] = fields.slice(i, i + 7) as [string, string, string, string, string, string, string];
    if (ae.includes("dependabot") || ae.endsWith("[bot]@users.noreply.github.com")) continue;
    if (!/^Signed-off-by: .+ <[^<>\s]+@[^<>\s]+>[^\S\n]*$/m.test(body)) {
      console.log(`::error::commit ${sha} ${subject} has no Signed-off-by (use: git commit -s / git rebase --signoff)`);
      fail = true;
    }
    for (const [name, email, role] of [[an, ae, "author"], [cn, ce, "committer"]] as const) {
      if (!placeholder({ name, email })) continue;
      console.log(
        `::error::commit ${sha} ${subject} has a placeholder identity as ${role}: ${name} <${email}> (set git config user.name/user.email to yours, then git commit --amend --reset-author or git rebase -r --exec 'git commit --amend --no-edit --reset-author')`,
      );
      fail = true;
    }
  }
  if (fail) {
    console.error("DCO: sign off every commit, see CONTRIBUTING.md#developer-certificate-of-origin-dco");
    process.exit(1);
  }
  console.log("DCO: all commits signed off");
}
