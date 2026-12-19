/**
 * Test files that must end every test with no retry timer of the crew store pending (see `checkCrewTimers` in setup.ts):
 * the check FAILS the test that leaves one. Every other file only has the timer cancelled after each test, so it cannot
 * reach the next file. Not every file can fail: whether a retry is pending at the end of a test depends on whether a
 * failed read happened in time, so a leak in a file that was never listed shows up on one machine and not on another
 * (CI found six on its first run). A file that is cleaned (`crew.dispose()` in its `afterEach`) can be added here.
 */
export const CREW_TIMER_STRICT: ReadonlySet<string> = new Set([
	"src/lib/crew/settings/serverPage/ServerSettingsPage.test.ts",
	"src/lib/crew/settings/serverPage/sectionsText.test.ts",
	"src/lib/crew/workspace/SidebarFooterServers.test.ts",
]);
