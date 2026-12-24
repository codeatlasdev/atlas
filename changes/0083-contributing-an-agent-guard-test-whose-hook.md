---
section: Fixed
areas: cli
---
**Contributing: an agent-guard test whose hook child is killed by a signal says so.** `scripts/agent-guard-e2e.test.ts` failed once under load with "Received: null" for the hook's exit code; the test helper now fails naming the signal and what the child printed, so a runtime that dies is never mistaken for a guard that let a call through.
