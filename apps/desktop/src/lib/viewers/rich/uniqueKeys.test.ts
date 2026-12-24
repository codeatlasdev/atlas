// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * Rich views key their lists by file content. A file that repeats a line threw `each_key_duplicate` and the view died
 * for good, so every model is unique where it is parsed. What is merged keeps every distinct value.
 */
import { expect, test } from "bun:test";
import { parse as yaml } from "yaml";
import { atlasModel } from "./atlas.ts";
import { composeModel } from "./compose.ts";
import { parseJustfile, parseMakefile } from "./makefile.ts";
import { cargoManifest, goMod, manifestFor, pyprojectManifest } from "./manifest.ts";
import { parseCodeowners, parseEditorconfig } from "./misc.ts";
import { workflowModel } from "./workflow.ts";
import { parseData } from "./data.ts";

/** What a keyed `{#each}` needs. */
const unique = (keys) => expect(keys).toEqual([...new Set(keys)]);

test("go.mod: several replace and exclude lines are one fact each, with every line in it", () => {
	const d = goMod(
		"module x\nreplace a => ./a\nreplace b => ./b\nexclude c v1\nexclude d v1\nrequire (\n\te v1.0.0\n\te v1.1.0\n)\n",
	);
	unique(d.facts.map((f) => f.label));
	const all = d.facts.map((f) => f.value).join("\n");
	for (const v of ["a => ./a", "b => ./b", "c v1", "d v1"]) expect(all).toContain(v);
	expect(d.groups[0].deps.map((x) => [x.name, x.range])).toEqual([["e", "v1.0.0, v1.1.0"]]);
});

test("Cargo.toml: repository equal to homepage is one link that says both", () => {
	const r = manifestFor(
		"cargo",
		'[package]\nname="x"\nrepository="https://e.dev"\nhomepage="https://e.dev"\n',
	);
	const links = r.manifest.links;
	unique(links.map((l) => l.url));
	expect(links[0].label).toContain(" · ");
	expect(cargoManifest({ workspace: { members: ["a", "a"] } }).workspaces).toEqual(["a"]);
});

test("pyproject: one requirement listed twice with different markers keeps both", () => {
	const d = pyprojectManifest({
		project: { dependencies: ["a>=1; python_version<'3'", "a>=2; python_version>='3'"] },
	});
	const deps = d.groups[0].deps;
	expect(deps.map((x) => x.name)).toEqual(["a"]);
	expect(deps[0].range).toBe(">=1, >=2");
	expect(deps[0].note).toContain("python_version<'3'");
	expect(deps[0].note).toContain("python_version>='3'");
});

test("atlas.yaml: repeated actions, env_files and depends_on", () => {
	const doc = atlasModel(
		parseData(
			`services:
  web:
    command: x
    depends_on: [db, db]
env_files: [.env, .env]
actions:
  - { key: t, label: Test, command: a }
  - { key: t, label: Test, command: b }
`,
			"yaml",
		).value,
	);
	unique(doc.actions.map((a) => a.id));
	expect(doc.actions.map((a) => a.command)).toEqual(["a", "b"]);
	expect(doc.envFiles).toEqual([".env"]);
	expect(doc.services[0].dependsOn.map((d) => d.name)).toEqual(["db"]);
	unique(doc.unknownDeps.map((u) => u.dep));
});

test("compose: repeated ports, volumes, env lines, env files, profiles and networks", () => {
	const s = composeModel(
		yaml(`services:
  web:
    ports: ["80:80", "80:80", { target: 53, published: 53, host_ip: 127.0.0.1 }, { target: 53, published: 53, host_ip: 10.0.0.1 }]
    volumes: ["a:/a", "a:/a"]
    environment: ["A=1", "A=1"]
    env_file: [.env, .env]
    profiles: [p, p]
    networks: [n, n]
    depends_on: [db, db]
`),
	).services[0];
	for (const list of [s.ports, s.volumes, s.env, s.envFiles, s.profiles, s.networks]) unique(list);
	// Two addresses are two ports.
	expect(s.ports).toHaveLength(3);
	expect(s.dependsOn).toHaveLength(1);
});

test("CODEOWNERS: an owner twice on a line counts once", () => {
	const d = parseCodeowners("* @a @a @b\n");
	expect(d.rules[0].owners).toEqual(["@a", "@b"]);
	expect(d.owners.get("@a")).toBe(1);
});

test(".editorconfig: a section written twice is one, later lines after earlier ones", () => {
	const d = parseEditorconfig("[*]\nindent_size = 2\n[*.md]\na = 1\n[*]\nindent_size = 4\n");
	unique(d.sections.map((s) => s.glob));
	expect(d.sections[0].props.map((p) => p.value)).toEqual(["2", "4"]);
});

test("Makefile and justfile: repeated include, target name and parameter", () => {
	const make = parseMakefile("include a.mk a.mk\nb b: c\n\techo\n");
	expect(make.includes).toEqual(["a.mk"]);
	unique(make.targets.map((t) => `${t.name}:${t.line}`));
	expect(parseJustfile("import 'x'\nimport 'x'\nr a a:\n  echo\n").includes).toEqual(["x"]);
	expect(parseJustfile("r a a:\n  echo\n").targets[0].params).toEqual(["a"]);
});

test("workflow: a trigger or need written twice", () => {
	const w = workflowModel(yaml("on: [push, push]\njobs:\n  a:\n    needs: [x, x]\n"));
	unique(w.triggers.map((t) => t.event));
	expect(w.jobs[0].needs).toEqual(["x"]);
	unique(w.unknownNeeds.map((u) => u.need));
});
