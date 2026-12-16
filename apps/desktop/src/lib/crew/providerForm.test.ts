// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { b64encode } from "#lib/b64.ts";
import {
	buildClaudeEnvLines,
	buildCodexConfigToml,
	buildOmpModelsYml,
	buildOpencodeConfig,
	parseProviderConfig,
} from "./providerConfig.ts";

// What a crew server has saved is read back from the very files the builders write, so the form opens filled.
describe("parseProviderConfig", () => {
	const gw = { baseUrl: "https://gw.example/v1", model: "gpt-5" };

	test("omp: URL, format and the model of the provider (not the summary model)", () => {
		const text = buildOmpModelsYml({ ...gw, apiFormat: "anthropic", summaryModel: "cc/claude-haiku-5-5" });
		expect(parseProviderConfig("omp", text)).toEqual({ ...gw, apiFormat: "anthropic" });
	});
	test("codex: URL and the model after the provider prefix", () => {
		expect(parseProviderConfig("codex", buildCodexConfigToml(gw))).toEqual({ ...gw, apiFormat: "openai" });
	});
	test("opencode: URL, model and format, key line left out", () => {
		const text = buildOpencodeConfig({ ...gw, apiFormat: "anthropic", apiKey: "sk-secret" });
		const withoutKey = text
			.split("\n")
			.filter((l) => !l.includes("apiKey"))
			.join("\n");
		expect(parseProviderConfig("opencode", withoutKey)).toEqual({ ...gw, apiFormat: "anthropic" });
	});
	test("claude: the base URL line", () => {
		const line = buildClaudeEnvLines({ baseUrl: gw.baseUrl, apiKey: "k" }).split("\n")[0];
		expect(parseProviderConfig("claude", line)).toEqual({
			baseUrl: gw.baseUrl,
			apiFormat: "anthropic",
			model: "",
		});
	});
	test("a file that is not the atlas gateway's is no provider", () => {
		expect(parseProviderConfig("codex", 'model = "gpt-5"\n')).toBeNull();
		expect(parseProviderConfig("omp", "providers:\n  other:\n    baseUrl: https://x\n")).toBeNull();
		expect(parseProviderConfig("omp", "")).toBeNull();
	});
});

let files: Record<string, string> = {};
const ran: string[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_c: string, a: { cmd: string; args: { argv?: string[] } }) => {
		if (a.cmd === "exec") {
			const script = a.args.argv?.[2] ?? "";
			ran.push(script);
			const hit = Object.entries(files).find(([path]) => script.includes(path));
			return { code: 0, stdout: hit ? b64encode(hit[1]) : "", stderr: "", timed_out: false };
		}
		if (_c === "provider_probe") return ["m1", "m2"];
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const { ProviderForm } = await import("./providerForm.svelte.ts");

beforeEach(() => {
	files = {};
	ran.length = 0;
});

describe("ProviderForm", () => {
	test("a test result goes stale the moment the URL, the key or the format change", async () => {
		const f = new ProviderForm();
		f.apiKey = "sk-1";
		await f.test();
		expect(f.testResult?.ok).toBe(true);
		f.apiKey = "sk-2";
		expect(f.testResult, "the old 'Connected' no longer describes the typed key").toBeNull();
		await f.test();
		expect(f.testResult?.ok).toBe(true);
		f.baseUrl = "https://other.example/v1";
		expect(f.testResult).toBeNull();
		await f.test();
		f.format = "anthropic";
		expect(f.testResult).toBeNull();
	});

	test("opens filled with what the server saved, and never reads the key back", async () => {
		files[".codex/config.toml"] = buildCodexConfigToml({ baseUrl: "https://gw.example/v1", model: "gpt-5" });
		const f = new ProviderForm();
		await f.load("ssh:a@b", "codex");
		expect(f).toMatchObject({
			baseUrl: "https://gw.example/v1",
			model: "gpt-5",
			format: "openai",
			apiKey: "",
			configured: true,
		});
		files = {};
		await f.load("ssh:a@b", "codex");
		expect(f.configured).toBe(false);
		expect(f.model).toBe("");
		// The one command that reads an opencode file drops the key's own line before it leaves the server.
		await f.load("ssh:a@b", "opencode");
		expect(ran.at(-1)).toContain("grep -v apiKey");
	});
});
