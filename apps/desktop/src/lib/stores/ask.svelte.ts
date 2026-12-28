/**
 * In-app replacements for `confirm()` / `prompt()` (native web dialogs look foreign in
 * a desktop app and `prompt()` is unreliable in WKWebView). One dialog at a time;
 * `AskDialog.svelte` renders `ask.current`.
 */

import type { Component } from "svelte";

interface AskRequest {
	title: string;
	description?: string;
	/** Present = text prompt with this initial value. */
	input?: string;
	placeholder?: string;
	confirmLabel: string;
	/** What "no" is called when it is a choice of its own. */
	cancelLabel?: string;
	destructive: boolean;
	/** A drawing above the buttons, loaded by the caller. */
	art?: Component;
	/** Closing it (Escape, a press outside) is no answer at all: resolves `null`. */
	dismissable?: boolean;
	resolve: (v: string | boolean | null) => void;
}

export const ask = $state<{ current: AskRequest | null }>({ current: null });

function open<T extends string | boolean | null>(req: Omit<AskRequest, "resolve">): Promise<T> {
	// A newer question cancels the one still showing.
	ask.current?.resolve(req.input === undefined && !req.dismissable ? false : null);
	return new Promise<T>((resolve) => {
		ask.current = { ...req, resolve: resolve as AskRequest["resolve"] };
	});
}

/** Yes/no question. `destructive` paints the confirm button red. */
export function confirmDialog(
	title: string,
	opts: { description?: string; confirmLabel?: string; cancelLabel?: string; destructive?: boolean } = {},
): Promise<boolean> {
	return open<boolean>({
		title,
		description: opts.description,
		confirmLabel: opts.confirmLabel ?? "Confirm",
		cancelLabel: opts.cancelLabel,
		destructive: opts.destructive ?? false,
	});
}

/** A question whose "no" is a choice of its own: `null` when it is closed without choosing. */
export function choiceDialog(
	title: string,
	opts: { description?: string; confirmLabel: string; cancelLabel: string; art?: Component },
): Promise<boolean | null> {
	return open<boolean | null>({ title, ...opts, destructive: false, dismissable: true });
}

/** Text question; resolves to the trimmed text, or `null` when cancelled or left empty. */
export async function promptDialog(
	title: string,
	opts: { value?: string; placeholder?: string; description?: string; confirmLabel?: string } = {},
): Promise<string | null> {
	const v = await open<string | null>({
		title,
		description: opts.description,
		input: opts.value ?? "",
		placeholder: opts.placeholder,
		confirmLabel: opts.confirmLabel ?? "OK",
		destructive: false,
	});
	return v?.trim() ? v.trim() : null;
}
