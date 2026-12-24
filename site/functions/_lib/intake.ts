// What the two intake endpoints of the app (/api/report, /api/usage) share. The callers are the CLI and Atlas
// Desktop, never a web page. Everything in a request is hostile input. Nothing is logged and no address is stored:
// the rate limit keys on a salted hash that also holds the day, and is purged with the rest.

export interface Env {
	DB: D1Database;
	RATE_SALT?: string;
}

export const DAY_S = 24 * 3600;
/** Retention of reports and of usage messages. The privacy text says the same number. */
export const KEEP_DAYS = 90;
const WINDOW_S = 3600;

export const json = (body: unknown, status = 200) =>
	new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" } });

export const fail = (error: string, status: number) => json({ ok: false, error }, status);

/** The body as a JSON object of at most `max` bytes, or the refusal to answer with. */
export async function readObject(request: Request, max: number): Promise<Record<string, unknown> | Response> {
	// Browsers send Origin on every cross-site POST: no page may file a report for its visitor.
	if (request.headers.has("origin")) return fail("forbidden", 403);
	if (!(request.headers.get("content-type") ?? "").startsWith("application/json")) return fail("unsupported_media_type", 415);
	const decoder = new TextDecoder();
	let text = "";
	let size = 0;
	// Content-Length may be absent or false: count what arrives and stop.
	for await (const chunk of (request.body ?? []) as AsyncIterable<Uint8Array>) {
		size += chunk.byteLength;
		if (size > max) return fail("too_large", 413);
		text += decoder.decode(chunk, { stream: true });
	}
	try {
		const value: unknown = JSON.parse(text + decoder.decode());
		if (value && typeof value === "object" && !Array.isArray(value)) return value as Record<string, unknown>;
	} catch {
		// Answered below.
	}
	return fail("bad_request", 400);
}

export const onlyKeys = (o: object, keys: string[]) => Object.keys(o).every((k) => keys.includes(k));
export const isText = (v: unknown, re: RegExp): v is string => typeof v === "string" && re.test(v);

export async function sha256(text: string): Promise<string> {
	const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
	return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/** A refusal when this client passed `perHour` requests of `kind`. Fails closed without the salt. */
export async function limited(env: Env, request: Request, kind: string, perHour: number, now: number): Promise<Response | null> {
	if (!env.RATE_SALT) return fail("unavailable", 503);
	const ip = request.headers.get("cf-connecting-ip") ?? "unknown";
	const bucket = `${kind}:${(await sha256(`${env.RATE_SALT}:${Math.floor(now / DAY_S)}:${ip}`)).slice(0, 32)}`;
	const row = await env.DB.prepare(
		`INSERT INTO rate_limit (bucket, count, window_start) VALUES (?1, 1, ?2)
		ON CONFLICT(bucket) DO UPDATE SET
			count = CASE WHEN ?2 - window_start >= ?3 THEN 1 ELSE count + 1 END,
			window_start = CASE WHEN ?2 - window_start >= ?3 THEN ?2 ELSE window_start END
		RETURNING count`,
	)
		.bind(bucket, now, WINDOW_S)
		.first<{ count: number }>();
	return row && row.count > perHour ? fail("rate_limited", 429) : null;
}

/** Retention: what is past it is deleted, not hidden. Runs on every write and daily (site/retention). */
export async function purge(db: D1Database, now: number): Promise<void> {
	const before = now - KEEP_DAYS * DAY_S;
	await db.prepare("DELETE FROM reports WHERE created_at < ?1").bind(before).run();
	await db.prepare("DELETE FROM usage WHERE received_at < ?1").bind(before).run();
	// The waitlist's limiter shares the table; its rows are minutes old when they matter.
	await db.prepare("DELETE FROM rate_limit WHERE window_start < ?1").bind(now - DAY_S).run();
}
