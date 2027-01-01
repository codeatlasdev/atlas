/**
 * The chats the dock's page has open: a `Conversation` each, straight over hostd, as the main window holds them
 * (`projectChat/chats.svelte.ts`, which needs the workspace the dock does not have).
 */
import { listen } from "@tauri-apps/api/event";
import { builtinAgent } from "#lib/agentRegistry.ts";
import { errText } from "#lib/api.ts";
import { wallTitle } from "#lib/chat/wall.ts";
import { hostCall } from "#lib/host.ts";
import { hostEvents } from "#lib/hostEventsApp.ts";
import { isHostFailure } from "#lib/hostText.ts";
import { m } from "#lib/i18n/m.ts";
import { Conversation } from "#lib/projectChat/conversation.ts";
import { createPictureCache } from "#lib/projectChat/pictureCache.ts";

export class DockChat {
	/** Moves with every change of the conversation: what a view reads it through. */
	version = $state(0);
	readonly conversation: Conversation;
	constructor(id: string) {
		this.conversation = new Conversation(
			id,
			hostCall,
			{
				error: errText,
				offline: isHostFailure,
				turnFailed: (why, agent) => wallTitle(why, builtinAgent(agent)?.label ?? agent),
				trustFirst: () => m.chat_needs_trust(),
			},
			() => this.version++,
		);
	}
}

const held = new Map<string, DockChat>();
let listening = false;
export const dockPictures = createPictureCache(32 * 1024 * 1024);

export function dockChat(id: string): DockChat {
	if (!listening) {
		listening = true;
		void listen<{ conversation?: unknown }>("host://event", (e) => {
			const to = e.payload.conversation;
			if (typeof to === "string") held.get(to)?.conversation.push(e.payload);
		});
		hostEvents.onReconnected(() => held.forEach((c) => void c.conversation.open()));
	}
	let chat = held.get(id);
	if (!chat) held.set(id, (chat = new DockChat(id)));
	return chat;
}
