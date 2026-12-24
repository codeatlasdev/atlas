// POST /api/report    { schema, kind, fingerprint, version, os, arch, channel, note, parts, key } -> { ok, number }
// DELETE /api/report  { number, key } -> { ok }
// A private report from the CLI or Atlas Desktop (crates/atlas-core/src/report.rs). The stored text is untrusted: it
// is shown as text by scripts/reports.ts and never reaches anything else by itself.

import { DAY_S, type Env, fail, isText, json, limited, onlyKeys, purge, readObject, sha256 } from "../_lib/intake";

const MAX_BODY = 128 * 1024;
const MAX_PART = 8 * 1024;
const MAX_NOTE = 1000;
/** A day's ceiling for everyone: a flood costs storage up to here and no further. */
const PER_DAY = 500;
const PARTS = ["error", "environment", "stack", "app_log", "stderr_log", "host_log", "activity"];
const KEYS = ["schema", "kind", "fingerprint", "version", "os", "arch", "channel", "note", "parts", "key"];
const HEX16 = /^[0-9a-f]{16}$/;
const HEX32 = /^[0-9a-f]{32}$/;

/** No control characters but newline and tab: nothing that drives a terminal. */
const printable = (s: string) => s.replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/g, "");

function partsOf(v: unknown): { id: string; text: string }[] | null {
	if (!Array.isArray(v) || v.length > PARTS.length) return null;
	const seen = new Set<string>();
	const out: { id: string; text: string }[] = [];
	for (const p of v as unknown[]) {
		if (!p || typeof p !== "object" || !onlyKeys(p, ["id", "text"])) return null;
		const { id, text } = p as Record<string, unknown>;
		if (typeof id !== "string" || !PARTS.includes(id) || seen.has(id)) return null;
		if (typeof text !== "string" || text.length > MAX_PART) return null;
		seen.add(id);
		out.push({ id, text: printable(text) });
	}
	return out;
}

export const onRequestPost: PagesFunction<Env> = async ({ request, env }) => {
	const b = await readObject(request, MAX_BODY);
	if (b instanceof Response) return b;
	const parts = partsOf(b.parts);
	const note = typeof b.note === "string" && b.note.length <= MAX_NOTE ? printable(b.note) : null;
	if (
		!onlyKeys(b, KEYS) ||
		b.schema !== 1 ||
		!isText(b.kind, /^(error|crash|manual)$/) ||
		!isText(b.fingerprint, HEX16) ||
		!isText(b.version, /^[0-9A-Za-z.+-]{1,40}$/) ||
		!isText(b.os, /^[a-z0-9_]{1,16}$/) ||
		!isText(b.arch, /^[a-z0-9_]{1,16}$/) ||
		!isText(b.channel, /^[a-z]{1,10}$/) ||
		!isText(b.key, HEX32) ||
		!parts ||
		note === null ||
		(!note && parts.length === 0)
	)
		return fail("bad_request", 422);

	const now = Math.floor(Date.now() / 1000);
	const no = await limited(env, request, "report", 10, now);
	if (no) return no;
	const keyHash = await sha256(b.key);
	const stored = () => env.DB.prepare("SELECT number FROM reports WHERE key_hash = ?1").bind(keyHash).first<{ number: number }>();
	// A retry whose first answer was lost.
	const before = await stored();
	if (before) return json({ ok: true, number: before.number });

	await purge(env.DB, now);
	const today = await env.DB.prepare("SELECT COUNT(*) AS n FROM reports WHERE created_at > ?1").bind(now - DAY_S).first<{ n: number }>();
	if (today && today.n >= PER_DAY) return fail("busy", 429);
	await env.DB.prepare(
		`INSERT INTO reports (key_hash, fingerprint, kind, version, os, arch, channel, note, parts, created_at)
		VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) ON CONFLICT(key_hash) DO NOTHING`,
	)
		.bind(keyHash, b.fingerprint, b.kind, b.version, b.os, b.arch, b.channel, note, JSON.stringify(parts), now)
		.run();
	const row = await stored();
	return row ? json({ ok: true, number: row.number }, 201) : fail("unavailable", 503);
};

export const onRequestDelete: PagesFunction<Env> = async ({ request, env }) => {
	const b = await readObject(request, 256);
	if (b instanceof Response) return b;
	if (!onlyKeys(b, ["number", "key"]) || !Number.isSafeInteger(b.number) || !isText(b.key, HEX32)) return fail("bad_request", 422);
	const no = await limited(env, request, "report-delete", 20, Math.floor(Date.now() / 1000));
	if (no) return no;
	// The same answer whether it was there or not: a number without its code learns nothing.
	await env.DB.prepare("DELETE FROM reports WHERE number = ?1 AND key_hash = ?2").bind(b.number, await sha256(b.key)).run();
	return json({ ok: true });
};

export const onRequest: PagesFunction<Env> = () => fail("method_not_allowed", 405);
