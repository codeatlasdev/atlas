/**
 * Owns: the rule for a crewmate's name before it is sent. hostd takes 1-40 characters after trimming
 * (`crewmates.rs::valid_name`, counted in characters, not UTF-16 units); the profile refuses the rest inline instead of
 * sending it and toasting the refusal.
 */
export const NAME_MAX = 40;

export type NameCheck =
	{ ok: true; name: string } | { ok: false; reason: "empty" } | { ok: false; reason: "long"; count: number };

export function checkName(raw: string): NameCheck {
	const name = raw.trim();
	if (!name) return { ok: false, reason: "empty" };
	const count = [...name].length;
	return count > NAME_MAX ? { ok: false, reason: "long", count } : { ok: true, name };
}
