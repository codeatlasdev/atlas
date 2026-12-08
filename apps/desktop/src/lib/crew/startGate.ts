/** The capability a crew server reports in `info.caps` when an automation can carry limits (#690). */
export const START_GATE_CAP = "start_gate";

/** Whether a crew server's `info.caps` has the limits of an automation. */
export function hasStartGate(caps: unknown): boolean {
	return Array.isArray(caps) && caps.includes(START_GATE_CAP);
}
