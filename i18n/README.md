# i18n

Atlas is written in English and translated into pt-BR (required) and any language a native speaker owns later. This
directory holds what every surface shares; the tools are in `scripts/i18n/`. **The procedure for changing text is
`.agents/skills/i18n/SKILL.md`**; this file says what the layout is and why.

## Layout

```
i18n/
  messages/<area>/        one folder per area, snake_case, small
    en.json               { "<area>_<name>": "English" | [variants] }
    pt-BR.json            the same keys, translated (one file per locale)
    meta.json             { "<key>": "description" | { "description", "platform", "distinct", "maxLength", "sentence" } }
    area.json             { "surface": "desktop" | "rust" | "site", "generated": "<command>" }   (not in common*; "generated" only for a generated area)
    lock.json             { "pt-BR": { "<key>": "<12 hex of sha256 of the English value>" } }   (written by the tools only)
  surfaces.json           the size budget and the output of each surface (no area lists)
  locales.json            the languages and their tier (source, required, community), with owners
  glossary.yaml           product terms: never translated, fixed renderings, gender, advice, per-platform nouns
  style/                  the writing guide and flagged-terms.yaml (the writing lint)
  hardcoded-baseline.jsonl today's offenders per file for each ratchet, one line each; it only shrinks
```

**Every key of an area starts with `<area>_`** (`settings_display_language` is in `messages/settings/`), and the longest
area name a key starts with owns it (`common_os_trash` is in `common_os`, not `common`). The key tells you the file, the
file tells you the keys, and a key means the same thing on every surface: Paraglide's `m.settings_display_language()`
and Rust's `t!("settings_display_language")` read the same entry. **A key lives in one area** (`dup-key`).

### Shared words are defined once

Cancel, Delete, Trash, the names of keys on a keyboard are not repeated per screen. Three areas, consumed by every surface
without listing: `common` (`common_action_cancel`, `common_state_loading`), `common_os` (the nouns that change with the
operating system: `common_os_trash`, `common_os_file_manager`), `common_keys` (Esc, Enter, PgUp). They hold terms, not
sentences (`common-sentence`: more than four words, or a sentence end, needs meta `sentence: "<reason>"`). A new English
text equal to a common one fails `dup-common` ("use `common_action_cancel`") unless its meta says `distinct: "<reason>"`.

A message references another with `{@common_os_trash}`; the reference is **inlined**, with selectors composed: "Moved to
{@common_os_trash}" is, without anyone writing it, an `os` select (Trash on macOS and Linux, Recycle Bin on Windows). A
message that references a plural one gets both selectors. References may only reach a common area or an area the same
surfaces consume (`dangling-ref`).

### area.json and surfaces.json

```jsonc
// i18n/messages/settings/area.json                 // i18n/messages/cli_config/area.json
{ "surface": "desktop" }                            { "generated": "UPDATE_FIXTURES=1 cargo test -p atlas-cli cli_i18n", "surface": "rust" }

// i18n/surfaces.json: per-surface config only
{ "budget": { "keys": 150, "bytes": 24576 },
  "surfaces": { "desktop": { "paraglide": "apps/desktop/.i18n" }, "rust": { "rust": "crates" }, "site": { "paraglide": "site/.i18n" } } }
```

An area declares its own surface in its own folder, so no file lists areas: two batches that add areas never touch the
same line (this is why every batch PR used to conflict on one `"areas": [...]` line). A surface consumes the three
common areas plus the areas whose `area.json` names it, explicitly (no prefix convention). An area with no `area.json`,
a malformed one, or one naming a surface `surfaces.json` does not define is an error (`area-surface`), and so is a
surfaces.json that still lists areas (the message names `area.json`, where they belong). `bun run i18n:add --new-area
--surface <s>` and `i18n:mv --new-area` write the file. A key's usage is searched only in the sources of the surfaces that consume its
area (`unused`: a key none of them references; `undefined-key`: a `m.x(` or `t!("x")` that names no key). The budget is
per area file: over 150 keys or 24 KB fails `budget` and the message names the sub-areas to split into, by key prefix.
`"generated"` marks an area whose English is written by a test (the clap help; the test writes its `area.json` too): checks
point at that command rather than at hand editing.

### Why meta.json, and why nothing generated is committed

- **meta.json, not descriptions inside en.json.** `en.json` and `pt-BR.json` stay the same plain shape: diffable side by
  side, translatable by a person or a model, hashable for the lock. A description (and flags such as `platform`) belongs
  to the English source only, and one folder holds everything of an area.
- **Paraglide's input is generated and gitignored.** Paraglide wants one file per locale for the whole app; the source is
  one folder per area. `bun run i18n:generate` (called by the apps before they compile) writes `apps/desktop/.i18n/` and
  `site/.i18n/`, sorted and deterministic, with references inlined. Committing it would duplicate the truth and invite
  merge conflicts.
- **Rust reads the same JSON.** `crates/atlas-i18n/build.rs` embeds `i18n/messages/<area>/<locale>.json` for `common*` and
  the areas of the `rust` surface and a small evaluator runs the same subset (variables, `{@refs}`, plural, exact, `os`).
  There is no second format and nothing to regenerate.
- **The mobile surface writes ARB.** `"mobile": { "arb": "apps/mobile/lib/l10n" }` makes `i18n:generate` write ICU
  plural/select `.arb` files with `@key.description`, one per language (`app_en.arb`, `app_pt.arb`: gen_l10n wants a base
  file for a regional locale, and the one Portuguese is Brazilian). `scripts/mobile-check.ts` generates them, then
  `flutter pub get` runs gen-l10n; nothing is committed. A mobile area's `area.json` says `"surface": "mobile"`.

## Message values

A value is a string (`Hello {name}`) or one variants object with `declarations`, `selectors` and `match`; markup tags
(`{#link}..{/link}`) exist for Paraglide only. Plural categories, an exact zero (a second selector on the same input) and
`os` (`mac`|`windows`|`*`) are the only selectors. `{@key}` is a reference. Keys of `match` list one literal (or `*`) per
selector; an earlier selector decides ties, a literal beats `*`. Anything else is a `catalog` error.

## Commands

```bash
bun run i18n:check [-- --json --surface x --status --info]   the gate: offline, seconds; in bun run check and check:changed
bun run i18n:find <text|key> [--json]          does it exist? where, in which languages, who uses it
bun run i18n:add <key> "English" --desc "..." [--pt-BR "..."] [--surface s] [--new-area] [--distinct "why"]
bun run i18n:mv <old> <new> [--new-area --surface s]   rename or move, with locks, references and call sites
bun run i18n:mv <dup> <existing> --into [--take pt-BR=dup]   fold a duplicate with the same English and the same role (dup-value)
bun run i18n:translate [--locale pt-BR] [--area x] [--surface y] [--dry-run]
bun run i18n:fix [--restamp <key>] [--baseline]           format files, rewrite locks, shrink the ratchet baseline
bun run i18n:add-locale <tag> [--owner @user]           a new language everywhere it is listed
bun run i18n:generate [--surface x]                     Paraglide/ARB inputs (the apps call it themselves)
bun run i18n:pseudo [-- --surface <s>] [-- --print <area>]   the en-XA pseudo-locale (gitignored; dev builds only, see below)
```

Each finding is one line, `file:line rule key message`, and any `error` makes the exit code 1; every message names the
command that fixes it. `warn` is for the reviewer and `info` is hidden unless asked for. `find`, `add` and `mv` take
`--json` and exit 1 with the fix in the error.

## What `i18n:check` enforces

| Rule | Meaning |
|---|---|
| `missing` | A key of the English the locale lacks, or an empty translation. Error in `required` locales, warning in `community`. |
| `outdated` / `unstamped` | The lock hash differs from the current English hash / the translation has no lock entry (`i18n:fix` stamps it). |
| `orphan` | A key in a translation that is not in the English of its area. Always an error. |
| `key`, `key-area`, `dup-key` | Keys are snake_case; start with their area's name (longest prefix owns); are defined once. |
| `placeholder`, `verbatim`, `plural` | Variables and markup must match; code spans and URLs identical; selectors and plural arms must match, and pt-BR needs `one` and `other`. A translation may add an exact-zero selector (`local countExact = count`) the English lacks. A plural selector never takes a number as an arm (`countPlural=0` never fires in Rust, which compares categories): exact numbers are a second selector. Compared on the resolved message, so a translation may write its own `os` select where the English references a term. |
| `pt-zero` | A pt-BR plural whose `one` variant prints the count (CLDR puts 0 in pt's `one`: "0 arquivo") needs an exact-zero arm (`countExact=0, countPlural=*`: "Nenhum arquivo"), or `i18n-allow pt-zero: <why, and the call site>` in the key's description when the code never calls it with 0. The English may keep "0 files". Error. |
| `description`, `length` | Every English key has a description in meta.json that is not just the text; meta `maxLength` caps every text. |
| `dnt`, `glossary`, `pt-pt` | Do-not-translate terms kept verbatim (error), glossary renderings (warning), pt-PT words in pt-BR (error). Waive one hit in the key's description: `i18n-allow dnt:log`. |
| `shortcut`, `platform-noun` | A glyph or `Cmd+` chord in a value (use `{key}`); `Mac`, `Finder`, `Windows`, `Explorer` in a message with no `os` select, unless meta `platform` says it is about one platform. |
| `dup-common`, `common-sentence` | See above. |
| `dup-value` | The same English under two non-common keys. Translated the same way in every locale: info only (two screens may say the same word; one shared key would couple them). Translated differently: a warning that shows both texts; align them, fold with `i18n:mv --into`, or mark a different role (a state vs a verb, another gender) with `i18n-distinct: <why>`. |
| `budget`, `area-surface`, `dangling-ref`, `generate` | Area size; an area with no, an unknown or a malformed surface declaration; a reference that does not resolve, loops or leaves the surfaces; a message a generator cannot express. |
| `unused`, `undefined-key`, `unconsumed-key` | A key nobody consuming it uses (common*, generated and `cli_*` areas exempt); a reference in a source to a key that is not there, or is in an area the surface does not consume. |
| `frozen` | A message function called where it runs once (module scope, `<script module>`, a class field, a `+layout.svelte` script, a command passed to `register`) keeps the first language after a live switch. Use a getter, a thunk, `$derived` or the template; waive with `// i18n-allow frozen: <why>`. Desktop and site; every file, no baseline. |
| `supported-sync` | `i18n/locales.json` equals `SUPPORTED` in `crates/atlas-core/src/lang.rs`, `CFBundleLocalizations` of `crates/atlas-desktop/Info.plist` and the `locales` of each Paraglide project. |
| `format`, `lock`, `config`, `catalog` | Files sorted, one key per line, LF; locks canonical; unknown locale files and a malformed surfaces.json (or one that still lists areas); unreadable JSON or a malformed variants object. |
| `hardcoded`, `shortcut`, `platform-check`, `writing-*` | The ratchets below. |
| `docs-frontmatter`, `docs-outdated`, `docs-structure`, `docs-missing` | Translated docs, below. |

### Translated docs

`docs/<locale>/<page>.md` carries front matter with `title`, `source` (the English file in `docs/`) and `source_sha`,
the **git blob sha** of that file when it was translated (`git hash-object docs/<source>`, quoted: an all-digit sha
unquoted is a YAML number). A different sha in a snapshot (no diff base) is a warning, because a page may lag behind main;
invalid front matter or a source that is gone is an error; a page without a translation is `info`; a changed heading count
or code block (comments aside) is a warning. pt-PT words in prose warn. The optional field `translation: machine` marks a
page a model translated and no person reviewed; the site shows a banner for it (an outdated page shows the outdated banner
instead), and the reviewer removes the line.

**A change owes the translation.** With a diff base (a pull request, a push, a local branch with `origin/main`, see
Ratchets below), a change that edits `docs/<page>.md` (or adds it) while the translation of a `required` locale is not
current (`source_sha` is not the blob sha of the English file as it is now) fails: `docs-outdated` is an **error** for the
edited page, and `docs-missing` is an error for a page the change adds. A page the change does not touch stays a warning,
so old drift never blocks an unrelated change. A typo fix in English therefore needs its twin restamped (a typo-only
change needs only a new `source_sha`; anything that changes meaning needs the translation updated first).

The escape, for a translation that cannot ship with the change, is in the twin's front matter:

```yaml
translation: pending
issue: https://github.com/codeatlasdev/atlas/issues/700
```

`pending` needs an `issue` that is a GitHub issue URL (and `issue` is valid only with `pending`). The page stays outdated
(a warning, and the site shows the outdated notice until `source_sha` matches), the issue is what tracks it. When the
translation lands, remove both lines; a `pending` flag on a current page warns. Any other `translation` value is an error.

### Ratchets: nothing above the baseline, anywhere

A ratchet is a scanner for something that exists today and must not spread (hardcoded text, shortcuts spelled by hand,
platform sniffing, flagged phrases in existing prose). **The baseline judges every file, in every mode** (a change under
review, a push to main, a manual run): a file with more offenders than its baseline line allows fails, and so does a
baseline line above the real count. Counting is one pass over the scan the check does anyway (about a second for the
whole repository). Why every file and not only the ones a change touches: the ratchet used to be seeded from a branch that
did not yet have two merged screens, and nothing looked at untouched files afterwards, so 54 offenders sat on main
unnoticed until a full run.

- **With a diff base** (the normal case: a git checkout; the resolver is `scripts/lib/base.ts`, shared with `check:changed` and CI), the files the
  change touches (committed, staged, unstaged, untracked; renames followed) also report what the change **adds**: the
  offenders of the file at the merge-base are counted with the same detector, and only the ones the change adds are
  reported, with `file:line`. Moving, reordering or re-wrapping old code adds nothing; one more copy of a string that was
  already there does. A new file starts at zero. A renamed file is allowed what its old path was; `i18n:fix` moves the line.
- **`hardcoded-baseline.jsonl`** is then the shrinking floor: today's count per file, kept by `bun run i18n:fix`, which
  only lowers it (`--baseline` starts a section that does not exist yet). A local merge does not conflict on it
  (`merge=union` in `.gitattributes`; GitHub's own merge ignores the attribute, and the merge train merges `origin/main`
  locally): one self-contained line `{"ratchet","file","count"}` per file, a branch only ever **lowers** a line and
  never deletes one (a fixed file keeps its line at 0, because a union merge brings a deleted line back but keeps both
  versions of a lowered one), and the reader takes the **smaller** count of a path that appears twice. After a merge the
  file may hold duplicates (the check does not mind, `i18n:fix` tidies them), and two branches that lowered the same file
  leave the count above the real one: the check reports it (see below), `i18n:fix` repairs it.
  `i18n:fix --prune-baseline` deletes the lines at 0 but keeps one per ratchet (a ratchet with no line has no section,
  and a new section is not checked for growth); run it alone, on a branch that does nothing else. A change that **raises** a count fails with
  `baseline-grew` ("fix the offenders, do not snapshot them"). A baseline **above** reality for a
  file (two branches lowered the same file, a file deleted) fails because a count above reality lets offenders come back
  unnoticed (`<ratchet>-baseline`: run `bun run i18n:fix`).
- **Without a diff base** (not a git checkout, no `origin/main` or `main`, or CI with no base) the baseline alone judges
  every file. CI runs the check on every push to main even when its tree was tested in its pull request.

`bun run i18n:check` says which mode it used (stderr; `ratchets` in `--json`). Where the base comes from, best first:
an explicit `ATLAS_BASE=<ref or sha>` (a bad one is an error); in CI a pull request uses the first parent of the merge
ref GitHub checked out (the exact main tip it was built on, so main code merged after the branch started is not the PR's),
a push uses the commit it replaced, anything else has no base; locally the merge-base with `origin/main`, else `main`
(`git fetch origin main` first: a stale `origin/main` makes everything main gained since look like part of your change).
The CI job and the paths that trigger it are declared in `scripts/checks/map.ts`, not here.

| Ratchet | Looks at | Flags |
|---|---|---|
| `svelte` (rule `hardcoded`) | `apps/desktop/src`, `site/src` `.svelte` files, parsed with `svelte/compiler` | Text nodes with letters and static `title`, `placeholder`, `aria-label`, `aria-description`, `alt`, `label`, `tooltip`, `description`, `message`. Not `<code>`, `<pre>`, `<kbd>`, `<script>`, `<style>`, or the node after `<!-- i18n-ignore -->`. |
| `rust` (rule `hardcoded`) | `src` of `atlas-cli`, `atlas-tui`, `atlas-desktop`, `atlas-host` | The format string of `println!`, `eprintln!`, `print!`, `eprint!`, `bail!`, `anyhow!` with letters outside `{..}`. Not test code (`mod tests` tail, `tests.rs`, `tests/`), machine output (`{}` only), `step:` lines, ANSI-only strings, or a line with `// i18n-ignore` (or the line above). |
| `rust-ui` (rule `hardcoded`) | the same four `src` dirs | The text of a call that is not a `println!`: the label of a Tauri menu item or submenu (`MenuItem::with_id/new`, `Submenu::new/with_items`, `PredefinedMenuItem::*`), `.set_text`, `.set_title`, `.set_tooltip`, `.tooltip`, `.title`, `.body` (a tray, a window, a notification builder), `.context("..")` / `.with_context(\|\| ..)`, and the text of a ratatui widget (`Span::raw`, `Span::styled`, `Line::from`, `Text::from`, `Paragraph::new`). It flags an argument that starts with a string literal (also through `Some(..)`, `format!(..)`, `&`, `\|\| `) with letters outside `{..}`. Same exemptions as `rust`. Its baseline is its own section (`rust-ui`), so it never moved the `rust` counts. |
| `shortcut` | the Svelte, TypeScript, Astro and Rust sources above | A modifier glyph or `Cmd+` style chord on a non-comment line. `keys.ts` and tests are exempt. |
| `platform-check` | the desktop and site sources | `navigator.platform` and `isMac =` anywhere but `apps/desktop/src/lib/keys.ts`. |
| `writing-*` | English docs, `README.md`, `skills/`, site content, `CHANGELOG.md` | Error-level hits of the writing lint. Translations under `docs/<locale>/` are not ratcheted: they are strict. |

#### Why the Rust scan is a text scanner and not clippy

Clippy's `disallowed-macros` is the obvious tool and the wrong one here:

- It has no baseline. Every one of the 575 user-facing call sites that exist today would fail `cargo clippy -D warnings`
  until it is migrated or carries `#[expect]`, so the lint could not be turned on before the migration it is meant to drive.
- It bans a macro, it does not read the format string. `println!("{}", json)`, the `step:` lines the desktop parses and
  every `--json` output are legitimate English and untranslated (823 call sites by raw count, about 30 % of them machine
  output). A macro ban cannot tell them apart.
- It cannot skip test code per macro without a `#[cfg(test)]` allow at each module, and it needs a full build of the crate
  to run, where the scanner is about half a second and needs no toolchain.

The price is a heuristic: it misses a user-facing string that reaches the user through `format!`, `write!` or a clap `about`
(menus, notifications, `.context` and ratatui spans are the `rust-ui` ratchet), and it reads text, not types. When a crate has migrated to catalog ids, turn on
`disallowed-macros` for it in its `clippy.toml` (no baseline needed once the count is zero) and drop it from `RUST_DIRS`.

## The pseudo-locale (en-XA)

`en-XA` is the English catalog accented (`Save` becomes `⟦Sávé ~~⟧`), padded by 35% and wrapped in `⟦ ⟧`: the layout pass
below reads it. It is a language of **development builds only**:

| Where | How it is enabled | Selected with |
|---|---|---|
| Desktop: `vite dev`, Atlas Lab (`desktop:lab`), `desktop:dev` | the dev server | Settings > General > Display language > "Pseudo (en-XA)", `ATLAS_LANG=en-XA`, or `locale_set` |
| Desktop: the debug app and agent instances (`desktop:build:app`, `desktop:build:debug`) | `TAURI_ENV_DEBUG=true` (set by the Tauri CLI) or `ATLAS_PSEUDO_LOCALE=1` while the frontend builds | the same |
| CLI, TUI, hostd, desktop shell (native menus, tray) | `cfg!(debug_assertions)`: a `cargo build` without `--release` | `ATLAS_LANG=en-XA`, `atlas config lang en-XA` |

A release build and the site never carry it: `project.inlang/settings.json` lists `en` and `pt-BR` and the release frontend is
compiled from that file untouched (`apps/desktop/scripts/paraglide.ts`; a dev build compiles a generated project in the
gitignored `.i18n/` that adds `en-XA`), `atlas_core::lang::SUPPORTED` stays `en, pt-BR` and `supported()` adds `en-XA` only
when `debug_assertions` is on, so `ATLAS_LANG=en-XA` (or a saved `en-XA`) is English in a release. The tests that hold this:
`atlas-core` `lang::tests` (also run with `cargo test --release`), `atlas-i18n` `the_locale_list_is_en_and_pt_br...`,
`apps/desktop/src/lib/i18n/pseudo.test.ts`, and `bun run bundle`, which fails when a release frontend names `en-XA`.

Nothing is committed and nothing goes stale: the dev build runs `i18n:pseudo --surface desktop` as part of generating its
messages, and the Rust side derives en-XA from the English catalog in memory (`crates/atlas-i18n/src/pseudo.rs`).
`i18n/pseudo-cases.json` holds the same texts for both implementations (`scripts/i18n/pseudo.ts` and `pseudo.rs` are each
tested against it). A debug app built before this existed has no en-XA: rebuild it.

## The layout pass

Portuguese is 20 to 30% longer than English: overflow, clipping and wrapping that breaks a row are
**bugs of the change that added the text**. The pseudo-locale `en-XA` is how you see them in English: every message accented, padded by 35%
and wrapped in `⟦ ⟧`, so a missing closing bracket is a truncation, plain text is something not extracted, and brackets
in the middle of a sentence are a sentence glued from pieces. It exists in **development builds only** (the dev server,
Atlas Lab, the debug app and agent instances; the CLI and TUI of a debug build); a release build and the site never list
it and read `ATLAS_LANG=en-XA` as English. It is generated on every dev build from the English catalog, so it is never
stale and nothing is committed. Exact steps, never a window on the user's screen (`.agents/skills/desktop-debug/SKILL.md`):

```bash
bun run desktop:agent -- --name <you>            # debug build: the first run builds it; a build from before en-XA existed needs `bun run desktop:build:app` again
export ATLAS_DEBUG_SOCK=/private/tmp/atlas-agent-<you>/debug.sock
atlas desktop debug eval 'return await window.__TAURI_INTERNALS__.invoke("locale_set", { tag: "en-XA" })'   # or Settings > General > Display language > "Pseudo (en-XA)"
atlas desktop debug click '<selector of the screen>' ; atlas desktop debug shot /tmp/<screen>-xa.png      # every changed screen
atlas desktop debug eval 'return await window.__TAURI_INTERNALS__.invoke("locale_set", { tag: null })'    # back to the saved language (Follow system)
```

Do the same with `pt-BR` (`tag: "pt-BR"`). Read the shots: a screen shows `⟦...⟧` everywhere, a screen that
still has plain text in en-XA is hardcoded text (the `i18n:check` ratchet counts it too), and anything
cut off, wrapped badly or overlapping is fixed in CSS (not by shorter text, unless the text is the problem). With
Atlas Lab (`bun run desktop:lab`) the same switch works in the browser; the Lab and `vite dev` regenerate en-XA when a
message changes. Rust: run the command with `ATLAS_LANG=en-XA` from a debug build (`target/debug/atlas ...`) in a
terminal 80 columns wide, and again with `ATLAS_LANG=pt-BR`; `atlas config lang` shows what decided the language.
Screenshots of the worst screens go in the PR.

## Tests that assert English text

Tests run in the base language: the desktop test setup starts in `en`, so `expect(text).toBe("Save")` stays true after a
component uses the catalog. Rules:

- **Never assert pt-BR text** outside the catalog tests (`apps/desktop/src/lib/i18n/*.test.ts`, `test/locale.ts`'s
  `inLocale("pt-BR", ...)`, the Rust `cli_i18n` and `atlas-i18n` tests). A feature test that needs another language
  renders inside `inLocale` and asserts the catalog's own value (`m.key()`), never a typed Portuguese sentence.
- A test that breaks because text moved asserts the **key's value** (`m.settings_general_scan()`) rather than being
  changed to a looser match. If it asserted a literal that is now computed, fix the test to read it from the catalog.
- Rust tests that read English output set the language explicitly (`ATLAS_LANG=en`, or `atlas_i18n` with the tag),
  never the machine's.
- A new `t!`/`m.*()` key without its pt-BR fails `i18n:check`; the test for it is the gate.

## The writing lint

`style/flagged-terms.yaml` is the spec (its header explains every field); `scripts/i18n/writing.ts` only applies it.
It reads catalog values of every locale (scope `ui`) and Markdown prose (scope `docs`: code, URLs, link targets, HTML
comments and front matter are skipped). Catalog values and `docs/<locale>/**` fail at the rule's severity; existing
English prose is ratcheted. Waive one hit, with a reason:

```md
<!-- writing-lint: allow em-dash: quoting a heading verbatim -->
```

In a catalog, put `writing-lint: allow RULE_ID: reason` in the key's description (meta.json); it covers every locale of the key.

## Translating with a model

`bun run i18n:translate` sends only what is missing or outdated, area by area. It needs `I18N_MODEL` and either
`ANTHROPIC_API_KEY` or `I18N_BASE_URL` (any OpenAI-compatible endpoint, Ollama included) with `I18N_API_KEY`. The prompt
carries the glossary entries that occur in the batch (and the per-platform nouns, genders and advice), `style/<locale>.md`,
each key's description, the previous translation of an outdated key, and up to 20 existing translations of the same area.
The answer is validated with the same rules as `i18n:check`; if one key fails nothing is written for that area and locale.
`--dry-run` prints the prompts and touches neither the network nor a file. Translation never runs in pull request CI (fork
PRs get no secrets): the author runs it, or a maintainer pushes the translation to the branch.

## Adding a language

`bun run i18n:add-locale es --owner @someone` adds the tag to `locales.json`, creates an empty `es.json` in every area,
and edits `SUPPORTED`, `CFBundleLocalizations`, the project settings and two lines of CODEOWNERS; `supported-sync` then keeps
those lists equal. A new language starts as `community`: missing keys warn and the UI falls back to English until a native
speaker owns it. It prints what is left (translate, style guide, docs).

## Adding a checker

A checker is one file in `scripts/i18n/checks/`; the runner finds it by glob, so a new surface never edits a shared file.

```ts
// scripts/i18n/checks/example.ts
import type { Checker } from "../types.ts";

const checker: Checker = {
  name: "example",
  async run(ctx) {
    // ctx.root is the repo root, ctx.surface the --surface filter; ctx.locales and ctx.glossary are loaded.
    // Return [] when there is nothing to check.
    return [{ rule: "missing", severity: "error", file: "i18n/messages/x/pt-BR.json", line: 3, key: "k", message: "... run bun run i18n:fix" }];
  },
  async status(ctx) { return []; }, // optional: rows for --status
};
export default checker;
```

Per-area rules are `checkArea` in `engine.ts`; rules across areas are `checks/messages.ts`; a source scan is a `RatchetDef` in
`ratchets.ts`. Tests live next to the code (`scripts/i18n/*.test.ts`, run by `bun test scripts`): they build a small valid
tree in a temp dir (`testkit.ts`), break one thing, and assert the rule goes red; copy that shape.
