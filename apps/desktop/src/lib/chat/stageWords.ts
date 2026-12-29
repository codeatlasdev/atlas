/**
 * Owns: the words of each step a message goes through before its turn starts (hostd's `StageCode`), read by the thread
 * and by the crew's header, sidebar and board.
 */
import { m } from "#lib/i18n/m.ts";

const STAGES: Record<string, () => string> = {
	queued: () => m.chat_stage_queued(),
	child: () => m.chat_stage_child(),
	cleaning_previous: () => m.chat_stage_cleaning_previous(),
	cleanup_stuck: () => m.chat_stage_cleanup_stuck(),
	previous_gate: () => m.chat_stage_previous_gate(),
	checking_engine: () => m.chat_stage_checking_engine(),
	getting_project: () => m.chat_stage_getting_project(),
	preparing_workspace: () => m.chat_stage_preparing_workspace(),
	server_busy: () => m.chat_stage_server_busy(),
	group_busy: () => m.chat_stage_group_busy(),
};

export const isStage = (code: string): boolean => code in STAGES;

/** Never empty, for a code of a newer hostd too. */
export const stageWords = (code: string): string => (STAGES[code] ?? (() => m.chat_stage_other()))();
