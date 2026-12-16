/**
 * Owns: the ways to reach a crewmate that live on its crew server, read for the profile: whether Telegram is set up
 * (`crew_telegram_status`, server-wide) and the phones paired with it (`mobile_devices`). Each is read on its own: a
 * crew server that predates one answers without the other, and the card says "unknown", never "none".
 */
import { hostCall } from "#lib/host.ts";
import { loadTelegramStatus, type TelegramStatus } from "#lib/crew/settings/telegram.ts";

export interface Reach {
	/** null: could not be read. */
	telegram: TelegramStatus | null;
	/** Names of the phones that are not revoked; null: could not be read. */
	phones: string[] | null;
}

export function parsePhones(r: unknown): string[] {
	const list = (r as { devices?: unknown } | null)?.devices;
	if (!Array.isArray(list)) return [];
	return list
		.filter(
			(d): d is { name: string; revoked?: boolean } => typeof d?.name === "string" && d.revoked !== true,
		)
		.map((d) => d.name);
}

export async function loadReach(hostKey: string): Promise<Reach> {
	const [telegram, phones] = await Promise.allSettled([
		loadTelegramStatus(hostKey),
		hostCall("mobile_devices", { host: hostKey }),
	]);
	return {
		telegram: telegram.status === "fulfilled" ? telegram.value : null,
		phones: phones.status === "fulfilled" ? parsePhones(phones.value) : null,
	};
}
