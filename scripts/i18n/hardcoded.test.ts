// The hardcoded-text ratchet: what the scanners flag, and the baseline that may only shrink.
import { afterAll, describe, expect, test } from "bun:test";
import { existsSync, rmSync } from "node:fs";
import { join } from "node:path";
import { readBaseline } from "./baseline.ts";
import { fix } from "./fix.ts";
import { scanDartSource } from "./hardcoded/dart.ts";
import { scanRustSource } from "./hardcoded/rust.ts";
import { scanRustUiSource } from "./hardcoded/rust_ui.ts";
import { scanSvelteSource } from "./hardcoded/svelte.ts";
import { type Finding, loadCtx } from "./types.ts";
import { BASELINE, baselineText, check, cleanup, finding, makeRepo, put, read, rulesOf } from "./testkit.ts";

afterAll(cleanup);

describe("Svelte scanner (svelte/compiler AST)", () => {
	test.each([
		["text node", "<p>Hello there</p>", 1],
		["static title attribute", '<button title="Save the file">{x}</button>', 1],
		["each listed attribute", '<Foo placeholder="a" aria-label="b" alt="c" label="d" tooltip="e" description="f" message="g" aria-description="h" title="i" />', 9],
		["text inside blocks", "{#if a}<b>Yes</b>{:else}<b>No</b>{/if}{#each xs as x}<i>Item</i>{/each}", 3],
		["text and attribute together", '<h1 title="Hi">Hello</h1>', 2],
	])("flags %s", (_name, src, n) => {
		expect(scanSvelteSource(src)).toHaveLength(n);
	});

	test.each([
		["an expression", "<p>{m.app_save_button()}</p>", 0],
		["a dynamic attribute", "<button title={m.x()} aria-label={`a ${b}`}>{x}</button>", 0],
		["text without letters", "<p>42 · 7 → {x} ×</p>", 0],
		["code, pre, kbd", "<code>atlas dev</code><pre>run it</pre><kbd>Cmd K</kbd>", 0],
		["script and style", "<script>const a = 'Hello world';</script><style>.a::after { content: 'Hello'; }</style>", 0],
		["the next sibling after an i18n-ignore comment", "<!-- i18n-ignore -->\n<p>Brand name</p>\n<p>Not ignored</p>", 1],
		["an unlisted attribute", '<a href="/docs" class="big" data-x="Hello" />', 0],
	])("does not flag %s", (_name, src, n) => {
		expect(scanSvelteSource(src)).toHaveLength(n);
	});

	test("reports the line of the violation", () => {
		expect(scanSvelteSource("<div>\n  <p>ok {x}</p>\n  <p>Hello</p>\n</div>").map((v) => v.line)).toEqual([2, 3]);
	});
});

describe("Dart scanner (the phone app)", () => {
	test.each([
		["Text with a literal", "Text('Try again')", 1],
		["a const Text", "const Text('Not now')", 1],
		["a named label, tooltip, hint and semantics label", "X(label: 'Save', tooltip: 'Copy', hintText: 'Name', semanticsLabel: 'Close')", 4],
		["text with an interpolation", "Text('${crewmate.name} is working')", 1],
		["each adjacent literal", "Text('Details '\n'copied')", 2],
		["a ternary branch", "Text(busy ? 'Starting…' : 'Start agent')", 2],
		["a literal returned as prose", "String day() { return 'Today, $date'; }", 1],
		["a switch arm", "final w = switch (k) { A => 'on deck', _ => 'needs you' };", 2],
		["a single lowercase word as the result of a switch arm", "final w = switch (k) { A => 'working', _ => 'idle' };", 2],
		["a single lowercase word as an arrow result", "String label(k) => 'idle';", 1],
		["a single lowercase word in a string map that is read as a lookup", "String f(k) => {'a': 'working', 'b': 'idle'}[k];", 2],
		["a single lowercase word in a Map<String, String>", "const Map<String, String> names = {'a': 'working', 'b': 'idle'};", 2],
		["a single lowercase word in a typed map literal", "final n = <String, String>{'a': 'idle'};", 1],
		["a text nested in a const widget", "const Row(children: [Text('Allow')])", 1],
		["the word of a ternary inside an interpolation", "Text('${n} ${n == 1 ? 'file' : 'files'}')", 2],
		["a fallback word inside an interpolation", "X(label: '${m['error'] ?? 'unknown'}')", 1],
		["a list of words", "final labels = ['Review', 'Answer']; const w = ['Open'];", 3],
		["the operand of a comparison inside Text", "Text(s.state == 'signed_in' ? l.a : l.b)", 0],
		["a text search argument is not read", "if (raw.contains('not allowed')) {}", 0],
		["a SnackBar content", "SnackBar(content: Text('Details copied'))", 1],
	])("flags %s", (_n, src, count) => {
		expect(scanDartSource(src)).toHaveLength(count);
	});

	test.each([
		["a message from the catalog", "Text(context.l10n.mobile_problem_try_again)", 0],
		["text without letters", "Text('·'); Text('$n'); Text('→')", 0],
		["a debug log", "debugPrint('atlas-mobile: connect failed: $e'); log('Could not open it');", 0],
		["an error thrown for the developer", "throw StateError('the computer refused'); throw ArgumentError('Expected a link');", 0],
		["a map key and an index", "final a = {'Reviewer': 1}; m['Reviewer'];", 0],
		["a comparison with a protocol word", "if (state == 'working' || kind != 'Not now') {}", 0],
		["a key, a path and a protocol token", "X(kind: 'per_subject', path: '/src', repo: 'owner/repo')", 0],
		["an import", "import 'package:atlas_mobile/core/ui/Problem.dart';", 0],
		["a comment and a doc comment", "// Text('Hello world')\n/// Text('Hello world')\n/* Text('Hello world') */", 0],
		["the line after an i18n-ignore comment", "// i18n-ignore: a font name\nX(label: 'Menlo');", 0],
		["a unit suffix that is returned", "String a() { return '${n}s'; }", 0],
		["a map key inside an interpolation", "Text('${m['error']}')", 0],
		["a single word in a JSON body handed to a call", "mux.call('crew_send', {'source': 'mobile', 'kind': 'review'});", 0],
		["a single word in a toJson map", "Map<String, dynamic> toJson() => {'type': 'schedule'};", 0],
		["the pattern of a switch arm", "final n = switch (k) { 'add' => 1, 'sub' => 2, _ => 0 };", 0],
		["a nested call that holds no literal", "Text(fmt(x))", 0],
	])("does not flag %s", (_n, src, count) => {
		expect(scanDartSource(src)).toHaveLength(count);
	});

	test("reports the line of the literal and quotes it", () => {
		expect(scanDartSource("Widget a() {\n  return Text(\n    'Try again',\n  );\n}\n")).toEqual([{ line: 3, text: "Try again" }]);
	});

	test("a ratchet with no baseline section fails a new offender at its line, in the phone's lib only", async () => {
		const root = await makeRepo();
		put(root, "apps/mobile/lib/a.dart", "Widget a() => Text('Hello there');\n");
		put(root, "apps/mobile/lib/l10n/app_localizations.dart", "String a = 'Hello there';\n");
		put(root, "apps/mobile/lib/core/demo/demo.dart", "String a = 'Hello there';\n");
		put(root, "apps/mobile/test/a_test.dart", "void main() { Text('Hello there'); }\n");
		expect(hardcoded(await check(root)).map((x) => `${x.file}:${x.line}`)).toEqual(["apps/mobile/lib/a.dart:1"]);
	});
});

describe("Rust scanner (format strings of println!/eprintln!/print!/eprint!/bail!/anyhow!)", () => {
	test.each([
		["println with text", 'println!("Hello world");', 1],
		["eprintln with a placeholder and text", 'eprintln!("error: {e}");', 1],
		["bail", 'bail!("no such file {}", p);', 1],
		["anyhow", 'let e = anyhow!("could not open {path}");', 1],
		["a raw string", 'println!(r#"Say "hi""#);', 1],
		["a multi-line literal", 'println!(\n    "Hello \\\n     world"\n);', 1],
		["a format spec next to text", 'println!("a: {x:>5}");', 1],
		["a code after a colorized prefix", 'println!("\\x1b[32m✓\\x1b[0m done");', 1],
	])("flags %s", (_n, src, count) => {
		expect(scanRustSource(src)).toHaveLength(count);
	});

	test.each([
		["machine output with no letters", 'println!("{}", json);', 0],
		["escaped braces only", 'println!("{{}}");', 0],
		["an expression instead of a literal", "bail!(err);\nanyhow!(e);\nprintln!();", 0],
		["a step line (parsed by the desktop)", 'println!("step: {key}");', 0],
		["only escape codes", 'print!("\\x1b[0m\\n");', 0],
		["a commented-out call", '// println!("Hello");', 0],
		["i18n-ignore on the line", 'println!("Hello"); // i18n-ignore', 0],
		["i18n-ignore on the line above", '// i18n-ignore: debug output\nprintln!("Hello");', 0],
		["other macros", 'let s = format!("Hello"); write!(f, "Hello")?;', 0],
		["the cfg(test) module tail", '#[cfg(test)]\nmod tests {\n    fn t() { println!("hello"); }\n}', 0],
	])("does not flag %s", (_n, src, count) => {
		expect(scanRustSource(src)).toHaveLength(count);
	});

	test("code before the test module still counts", () => {
		expect(scanRustSource('fn a() { println!("Hello"); }\n#[cfg(test)]\nmod tests {\n    fn t() { println!("x y"); }\n}')).toHaveLength(1);
	});

	test("a single #[cfg(test)] item does not hide the rest of the file", () => {
		expect(scanRustSource('#[cfg(test)]\nuse foo::bar;\nfn a() { println!("Hello"); }')).toHaveLength(1);
	});
});

describe("Rust UI scanner (native menus, notifications, error contexts, ratatui spans)", () => {
	test.each([
		["MenuItem::with_id label", 'MenuItem::with_id(app, "open", "Open Atlas", true, None::<&str>)?;', 1],
		["MenuItem::new label", 'MenuItem::new(app, "Quit", true, None::<&str>)?;', 1],
		["a label on the next line", 'MenuItem::with_id(\n    app,\n    ID_OPEN,\n    "Open Atlas",\n    true,\n    None::<&str>,\n)?;', 1],
		["Submenu::with_items title", 'Submenu::with_items(app, "Edit", true, &[&a])?;', 1],
		["Submenu::new title", 'tauri::menu::Submenu::new(app, "Capture", true)?;', 1],
		["a predefined item's text", 'PredefinedMenuItem::quit(app, Some("Quit Atlas"))?;', 1],
		["a tray tooltip and title", 'tray.set_tooltip(Some("Atlas is running")).ok();\ntray.set_title(Some("Atlas"));', 2],
		["a notification builder", 'app.notification().builder().title("Capture failed").body("It did not work").show();', 2],
		["a notification chain across lines", 'app\n    .notification()\n    .builder()\n    .title("Capture failed")\n    .body(message)\n    .show();', 1],
		["an anyhow context", 'let f = read(p).context("could not read the file")?;', 1],
		["a formatted context", 'read(p).with_context(|| format!("could not read {}", p.display()))?;', 1],
		["a ratatui span and line", 'let a = Span::raw("Press q to quit");\nlet b = Line::from("Services");', 2],
		["a styled span", 'Span::styled("Running", style)', 1],
	])("flags %s", (_n, src, count) => {
		expect(scanRustUiSource(src)).toHaveLength(count);
	});

	test.each([
		["a label from the catalog", 'MenuItem::with_id(app, "open", t!("native_tray_open"), true, None::<&str>)?;', 0],
		["a label from a variable", 'MenuItem::with_id(app, id, label, true, None::<&str>)?;', 0],
		["an id that is a literal (the text is the next argument)", 'MenuItem::with_id(app, "open", label, true, None::<&str>)?;', 0],
		["a separator", "PredefinedMenuItem::separator(app)?;", 0],
		["a context from a variable", "read(p).context(msg)?;", 0],
		["a glyph or spacing span", 'Span::raw("  ");\nSpan::raw("│");\nLine::from("{}");', 0],
		["a body that is a variable", "builder.title(title).body(body);", 0],
		["a commented-out call", '// MenuItem::new(app, "Quit", true, None::<&str>)', 0],
		["i18n-ignore on the line above", '// i18n-ignore: window title is the product name\nbuilder.title("Atlas");', 0],
		["the cfg(test) module tail", '#[cfg(test)]\nmod tests {\n    fn t() { x.context("test only"); }\n}', 0],
		["a string that mentions the call", 'let s = "call .title(\\"x\\") later";', 0],
	])("does not flag %s", (_n, src, count) => {
		expect(scanRustUiSource(src)).toHaveLength(count);
	});

	test("reports the line of the text and quotes it", () => {
		const v = scanRustUiSource('fn a() {\n    x.context("could not read it")?;\n}\n');
		expect(v).toEqual([{ line: 2, text: "could not read it" }]);
	});

	test("the rust-ui ratchet is its own baseline section: it never moves the rust counts", async () => {
		const root = await makeRepo();
		put(root, "crates/atlas-tui/src/lib.rs", 'pub fn a() { let _ = f().context("could not read it"); }\n');
		expect(hardcoded(await check(root)).map((x) => x.file)).toEqual(["crates/atlas-tui/src/lib.rs"]);
		put(root, BASELINE, baselineText({ "rust-ui": { "crates/atlas-tui/src/lib.rs": 1 } }));
		expect(rulesOf(await check(root), "error")).toEqual([]);
		put(root, "crates/atlas-tui/src/lib.rs", "pub fn a() {}\n");
		expect(finding(await check(root), "hardcoded-baseline")?.key).toBe("crates/atlas-tui/src/lib.rs");
		fix(loadCtx(root));
		expect(baselineOf(root)["rust-ui"]).toEqual({ "crates/atlas-tui/src/lib.rs": 0 });
	});
});

const SVELTE = "apps/desktop/src/New.svelte";
const baselineOf = (root: string) => readBaseline(root);
const hardcoded = (fs: Finding[]) => fs.filter((f) => f.rule === "hardcoded");

describe("the baseline only shrinks", () => {
	test("a new violation is an error at its line; fix never adds it to the baseline", async () => {
		const root = await makeRepo();
		put(root, SVELTE, "<div>\n<p>Hello there</p>\n</div>\n");
		const f = finding(await check(root), "hardcoded");
		expect(f).toMatchObject({ severity: "error", file: SVELTE, line: 2 });
		fix(loadCtx(root));
		expect(baselineOf(root).svelte?.[SVELTE]).toBeUndefined();
		expect(hardcoded(await check(root))).toHaveLength(1);
	});

	test("a file at its baseline is quiet; one more violation fails; one fewer demands a shrink", async () => {
		const root = await makeRepo();
		put(root, SVELTE, "<p>One</p>\n<p>Two</p>\n");
		put(root, BASELINE, baselineText({ svelte: { [SVELTE]: 2 } }));
		expect(await check(root)).toEqual(expect.not.arrayContaining([expect.objectContaining({ rule: "hardcoded" })]));

		put(root, SVELTE, "<p>One</p>\n<p>Two</p>\n<p>Three</p>\n");
		expect(hardcoded(await check(root))).toHaveLength(3);

		put(root, SVELTE, "<p>One</p>\n");
		const stale = finding(await check(root), "hardcoded-baseline");
		expect(stale).toMatchObject({ severity: "error", key: SVELTE });
		expect(stale?.message).toContain("i18n:fix");

		fix(loadCtx(root));
		expect(baselineOf(root).svelte?.[SVELTE]).toBe(1);
		expect(rulesOf(await check(root), "error")).toEqual([]);
	});

	test("fix never raises a baseline, and keeps the line of a file that is clean or gone at 0", async () => {
		const root = await makeRepo();
		put(root, SVELTE, "<p>One</p>\n<p>Two</p>\n<p>Three</p>\n");
		put(root, BASELINE, baselineText({ svelte: { [SVELTE]: 1, "apps/desktop/src/Gone.svelte": 4 } }));
		fix(loadCtx(root));
		expect(baselineOf(root).svelte).toEqual({ [SVELTE]: 1, "apps/desktop/src/Gone.svelte": 0 });
	});

	test("--baseline seeds a missing section from today's counts, once; later runs only shrink", async () => {
		const root = await makeRepo();
		put(root, SVELTE, "<p>One</p>\n<p>Two</p>\n");
		put(root, "crates/atlas-cli/src/main.rs", 'fn main() {\n    println!("Hello");\n}\n');
		rmSync(join(root, BASELINE));
		fix(loadCtx(root));
		expect(existsSync(join(root, BASELINE))).toBe(false);
		fix(loadCtx(root), { baseline: true });
		expect(baselineOf(root)).toEqual({ rust: { "crates/atlas-cli/src/main.rs": 1 }, svelte: { [SVELTE]: 2 } });
		expect(rulesOf(await check(root), "error")).toEqual([]);
		put(root, SVELTE, "<p>One</p>\n<p>Two</p>\n<p>Three</p>\n<p>Four</p>\n");
		fix(loadCtx(root), { baseline: true });
		expect(baselineOf(root).svelte?.[SVELTE]).toBe(2);
		expect(hardcoded(await check(root)).length).toBeGreaterThan(0);
	});

	test("the Rust ratchet works the same way, and skips tests", async () => {
		const root = await makeRepo();
		put(root, "crates/atlas-tui/src/lib.rs", 'pub fn a() { eprintln!("something failed"); }\n#[cfg(test)]\nmod tests {\n    fn t() { println!("test only"); }\n}\n');
		put(root, "crates/atlas-tui/src/tests.rs", 'fn t() { println!("also test only"); }\n');
		put(root, "crates/atlas-tui/src/tests/more.rs", 'fn t() { println!("also test only"); }\n');
		const f = hardcoded(await check(root));
		expect(f.map((x) => x.file)).toEqual(["crates/atlas-tui/src/lib.rs"]);
		expect(f[0].line).toBe(1);
		put(root, BASELINE, baselineText({ rust: { "crates/atlas-tui/src/lib.rs": 1 } }));
		expect(rulesOf(await check(root), "error")).toEqual([]);
		put(root, "crates/atlas-tui/src/lib.rs", "pub fn a() {}\n");
		expect(finding(await check(root), "hardcoded-baseline")?.key).toBe("crates/atlas-tui/src/lib.rs");
	});

	test("--surface keeps the other surface's ratchet out of the run", async () => {
		const root = await makeRepo();
		put(root, SVELTE, "<p>Hello</p>\n");
		expect(hardcoded(await check(root, "site"))).toEqual([]);
		expect(hardcoded(await check(root, "desktop"))).toHaveLength(1);
	});

	test("a file the scanner cannot parse is an error, never silently clean", async () => {
		const root = await makeRepo();
		put(root, SVELTE, "<div><p>unclosed\n");
		expect(finding(await check(root), "hardcoded")?.message).toContain("cannot parse");
	});
});
