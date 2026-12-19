/**
 * Test files that still end a test with a retry timer of the crew store pending (see `checkCrewTimers` in setup.ts): a
 * failed read of a server schedules one and nothing in these files stops it. The check cancels the timer after each
 * of their tests (so it cannot reach the next file) and does not fail them. A file that stops leaking leaves this list
 * (call `crew.dispose()` in its `afterEach`); a new file is never added: it calls `crew.dispose()` itself, or the check
 * fails its test.
 */
export const CREW_TIMER_LEAKERS: ReadonlySet<string> = new Set([
	"src/lib/crew/chat/chatDictated.test.ts",
	"src/lib/crew/chat/chatDrafts.test.ts",
	"src/lib/crew/chat/chatFollowUp.test.ts",
	"src/lib/crew/chat/chatReadAloud.test.ts",
	"src/lib/crew/chat/chatSend.test.ts",
	"src/lib/crew/chat/chatThread.test.ts",
	"src/lib/crew/chat/engineSetupCard.test.ts",
	"src/lib/crew/chat/taskThreadPolish.test.ts",
	"src/lib/crew/chat/voiceCards.test.ts",
	"src/lib/crew/commandId.test.ts",
	"src/lib/crew/onboarding/connectBrowsers.test.ts",
	"src/lib/crew/onboarding/connectSignin.test.ts",
	"src/lib/crew/onboarding/sshHostPicker.test.ts",
	"src/lib/crew/recruit/RecruitPanel.test.ts",
	"src/lib/crew/recruit/recruit.test.ts",
	"src/lib/crew/settings/runNow.test.ts",
	"src/lib/stores/crewLife.test.ts",
	"src/lib/stores/crewSync.test.ts",
]);
