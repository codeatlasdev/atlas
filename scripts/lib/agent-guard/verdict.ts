// The guard's answer to one tool call, and how an action's maintainer override lifts a refusal.
import { type Action, type Ctx, OVERRIDE_ENV } from "./context";

export type Verdict = { allow: true } | { allow: false; action: Action | "self-override"; message: string };

export const ALLOW: Verdict = { allow: true };

/** A refusal naming `action`, or `undefined` when the maintainer's override lifts it. */
export function deny(ctx: Ctx, action: Action, message: string): Verdict | undefined {
	if (ctx.override.has("all") || ctx.override.has(action)) return undefined;
	return { allow: false, action, message: `${message}\nMaintainer override, set before the session starts (never by the agent): ${OVERRIDE_ENV}=${action}` };
}
