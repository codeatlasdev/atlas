// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * A crew server's settings are rows of the registry (so search and deep links find them) that live on a page of the
 * Crew workspace, once per server. These tests pin how a hit becomes "which server" and where a link goes.
 */
import "../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { SERVER_SECTIONS } from "#lib/crew/settings/serverPage/sections.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
const { REGISTRY, SECTIONS, crumb, resolveSection, searchSettings, withServers } = await import("./index.ts");
const { updates } = await import("#lib/stores/updates.svelte.ts");

const one = [{ key: "ssh:atlas-crew@north", name: "north" }];
const two = [...one, { key: "ssh:atlas-crew@south", name: "south" }];

describe("the server page's sections are the registry's", () => {
	const category = REGISTRY.find((c) => c.id === "crew-server");
	test("same ids, same order, each named and described", () => {
		expect(category.pages.map((p) => p.id)).toEqual([...SERVER_SECTIONS]);
		for (const p of category.pages) {
			expect(p.label, p.id).toBeTruthy();
			expect(p.description, p.id).toMatch(/^[A-Z].*[.]$/);
		}
	});
	test("it is not a sidebar entry of the Settings dialog", () => {
		expect(SECTIONS.map((s) => s.id)).not.toContain("crew-server");
	});
});

describe("searching a crew server's setting", () => {
	test("with one server the hit is one and the page opens on it", () => {
		const hits = withServers(searchSettings("telegram"), one);
		expect(hits.filter((h) => h.id === "crew-telegram")).toHaveLength(1);
		expect(hits.find((h) => h.id === "crew-telegram").server).toBeUndefined();
		expect(crumb(hits.find((h) => h.id === "crew-telegram"))).toBe("Crew server settings › Integrations");
	});
	test("with two servers the person chooses by choosing the hit: one per server", () => {
		const hits = withServers(searchSettings("telegram"), two).filter((h) => h.id === "crew-telegram");
		expect(hits.map((h) => h.server.key)).toEqual(two.map((s) => s.key));
		expect(hits.map(crumb)).toEqual([
			"Crew server settings › Integrations · north",
			"Crew server settings › Integrations · south",
		]);
	});
	test("with no server there is nowhere to open it: no hit, while this computer's settings still match", () => {
		expect(withServers(searchSettings("telegram"), []).some((h) => h.section === "crew-server")).toBe(false);
		expect(withServers(searchSettings("dictation"), []).some((h) => h.id === "crew-dictation-key")).toBe(
			true,
		);
	});
});

describe("deep links", () => {
	test("a row id of a server's page names its section", () => {
		expect(resolveSection("crew-telegram")).toEqual({
			section: "crew-server",
			tab: "integrations",
			item: "crew-telegram",
		});
		expect(resolveSection("short-replies")).toMatchObject({ section: "crew-server", tab: "agents" });
		expect(resolveSection("crew-server/devices")).toEqual({ section: "crew-server", tab: "devices" });
	});
	test("show() hands a server's page to the Crew workspace instead of opening the dialog on it", () => {
		updates.open = false;
		updates.crewServer = null;
		updates.show("crew-telegram");
		expect(updates.open).toBe(false);
		expect(updates.crewServer).toEqual({ section: "integrations", item: "crew-telegram" });
		updates.crewServer = null;
		updates.show("crew");
		expect(updates.open).toBe(true);
		expect(updates.crewServer).toBeNull();
		updates.open = false;
	});
});
