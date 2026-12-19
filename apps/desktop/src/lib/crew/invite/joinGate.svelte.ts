/**
 * Whether the join sheet has ever been wanted: the app layout loads `JoinSheet.svelte` (and with it the crew store's
 * join code) the first time an invite link arrives, so it never weighs on startup. Set by `joinSheet.show`.
 */
export const joinGate = $state({ wanted: false });
