/** Owns: how a tool row reads (its duration). Pure. */
import { formatNumber } from "#lib/i18n/fmt.ts";

/** `340 ms`, `1.3 s`, `2 min`: a call's duration in the app's language (CLDR units, narrow). */
export function fmtDuration(ms: number): string {
	const unit = (n: number, u: string, fraction = 0) =>
		formatNumber(n, { style: "unit", unit: u, unitDisplay: "narrow", maximumFractionDigits: fraction });
	if (ms < 1000) return unit(ms, "millisecond");
	if (ms < 60_000) return unit(ms / 1000, "second", 1);
	return unit(ms / 60_000, "minute");
}
