// POST /api/usage    { schema, id, version, os, arch, channel, milestones } -> { ok }
// DELETE /api/usage  { id } -> { ok }
// The opt-in weekly signal (crates/atlas-core/src/usage.rs). Any field that is not listed refuses the message: the
// server cannot collect more than the client promises to send.

import { DAY_S, type Env, fail, isText, json, limited, onlyKeys, purge, readObject } from "../_lib/intake";

const KEYS = ["schema", "id", "version", "os", "arch", "channel", "milestones"];
const MILESTONES = ["project_added", "stack_healthy", "agent_session"];
const ID = /^[0-9a-f]{32}$/;
/** A day's ceiling of new rows, for everyone. */
const PER_DAY = 20_000;

export const onRequestPost: PagesFunction<Env> = async ({ request, env }) => {
	const b = await readObject(request, 1024);
	if (b instanceof Response) return b;
	const milestones = b.milestones;
	if (
		!onlyKeys(b, KEYS) ||
		b.schema !== 1 ||
		!isText(b.id, ID) ||
		!isText(b.version, /^[0-9A-Za-z.+-]{1,40}$/) ||
		!isText(b.os, /^[a-z0-9_]{1,16}$/) ||
		!isText(b.arch, /^[a-z0-9_]{1,16}$/) ||
		!isText(b.channel, /^[a-z]{1,10}$/) ||
		!Array.isArray(milestones) ||
		milestones.length > MILESTONES.length ||
		!milestones.every((m) => MILESTONES.includes(m as string))
	)
		return fail("bad_request", 422);

	const now = Math.floor(Date.now() / 1000);
	const no = await limited(env, request, "usage", 10, now);
	if (no) return no;
	await purge(env.DB, now);
	const today = await env.DB.prepare("SELECT COUNT(*) AS n FROM usage WHERE received_at > ?1").bind(now - DAY_S).first<{ n: number }>();
	if (today && today.n >= PER_DAY) return fail("busy", 429);
	await env.DB.prepare(
		`INSERT INTO usage (id, week, version, os, arch, channel, milestones, received_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
		ON CONFLICT(id, week) DO UPDATE SET version = ?3, os = ?4, arch = ?5, channel = ?6, milestones = ?7, received_at = ?8`,
	)
		.bind(b.id, Math.floor(now / (7 * DAY_S)), b.version, b.os, b.arch, b.channel, [...new Set(milestones)].join(","), now)
		.run();
	return json({ ok: true });
};

export const onRequestDelete: PagesFunction<Env> = async ({ request, env }) => {
	const b = await readObject(request, 256);
	if (b instanceof Response) return b;
	if (!onlyKeys(b, ["id"]) || !isText(b.id, ID)) return fail("bad_request", 422);
	const no = await limited(env, request, "usage-delete", 20, Math.floor(Date.now() / 1000));
	if (no) return no;
	await env.DB.prepare("DELETE FROM usage WHERE id = ?1").bind(b.id).run();
	return json({ ok: true });
};

export const onRequest: PagesFunction<Env> = () => fail("method_not_allowed", 405);
