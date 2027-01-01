/**
 * The sentence of each `chat.*` code a project chat fails with (`crates/atlas-host/src/chat/error.rs`), for
 * `#lib/hostMessages.ts`.
 */
import { m } from "#lib/i18n/m.ts";

export function renderChat(code: string, s: (k: string) => string | undefined): string | undefined {
	switch (code) {
		case "chat.unknown_engine": {
			const agent = s("agent");
			return agent === undefined ? undefined : m.chat_wire_unknown_engine({ agent });
		}
		case "chat.engine_missing": {
			const agent = s("agent");
			return agent === undefined ? undefined : m.chat_wire_engine_missing({ agent });
		}
		case "chat.unknown_conversation":
			return m.chat_wire_unknown_conversation();
		case "chat.bad_folder":
			return m.chat_wire_bad_folder();
		case "chat.bad_session":
			return m.chat_wire_bad_session();
		case "chat.session_in_terminal":
			return m.chat_wire_session_in_terminal();
		case "chat.released":
			return m.chat_wire_released();
		case "chat.release_cancelled":
			return m.chat_wire_release_cancelled();
		case "chat.busy":
			return m.chat_wire_busy();
		case "chat.unsupported": {
			const agent = s("agent");
			return agent === undefined ? undefined : m.chat_wire_unsupported({ agent });
		}
		case "chat.ask_gone":
			return m.chat_wire_ask_gone();
		case "chat.helper_gone":
			return m.chat_helper_not_running();
		case "chat.not_queued":
			return m.chat_wire_not_queued();
		case "chat.empty_message":
			return m.chat_wire_empty_message();
		case "chat.record_newer":
			return m.chat_wire_record_newer();
		case "chat.record_unreadable":
			return m.chat_wire_record_unreadable();
		case "chat.too_many":
			return m.chat_wire_too_many();
		case "chat.picture_gone":
			return m.chat_wire_picture_gone();
		case "chat.upgrading":
			return m.chat_wire_upgrading();
		case "chat.store_failed":
			return m.chat_wire_store_failed();
		case "chat.forbidden":
			return m.chat_wire_forbidden();
		case "chat.folder_not_trusted": {
			const root = s("root");
			return root === undefined ? undefined : m.chat_wire_folder_not_trusted({ root });
		}
		case "chat.bad_profile":
			return m.chat_wire_bad_profile();
		case "chat.bad_file":
			return m.chat_wire_bad_file();
		case "chat.helper_limit":
			return m.chat_wire_helper_limit();
		case "chat.crew_off":
			return m.chat_wire_crew_off();
		case "chat.bad_answer":
			return m.chat_wire_bad_answer();
		case "chat.bad_upload":
			return m.chat_wire_bad_upload();
		case "hostd.request_too_large":
			return m.chat_wire_request_too_large();
		default:
			return undefined;
	}
}
