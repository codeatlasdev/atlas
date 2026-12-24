# Atlas Crew: autonomous organizations, architecture baseline

Verified architecture baseline for the RFC [Atlas Crew: Autonomous Organizations and Agent Operating System](rfc.md), taken on `main` at `72b47fc3` (2026-11-20). Research only: no production code was changed to write it. Every capability is classified from source code and, where possible, from tests that were run.

## The short version

- Atlas Crew already has the core of an agent operating system: hostd owns every agent process, decides every tool call of engines that can ask, isolates each crewmate as its own Linux user with its own cgroup and firewall chain, persists and recovers tasks, audits decisions, and reaches people on desktop, phone and Telegram.
- It lacks five things around its task funnel: **policy as data**, a **run record** that knows its parent and what it did outside, a **gate** in front of every automatic start, **delegation** through hostd, and **one notification policy**. Budgets, project profiles, an egress rule per crewmate and a sandboxed browser complete what a crew needs to work alone on a repository.
- None of it needs a new database, queue, workflow engine or protocol bump.
- `1.5.0-alpha.29` delivers that for four real repositories (atlas, ac, zelvo, wi), with merge, release and deploy kept as human steps enforced by policy. Organization, goals, organization memory, interop and evaluation follow on the roadmap.

## Documents

| Document | What it answers |
|---|---|
| [current-state.md](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/architecture/crew-autonomous-organizations/current-state.md) | What exists today, layer by layer, with file and test evidence, defects found, and the compatibility constraints any change must respect |
| [capability-matrix.md](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/architecture/crew-autonomous-organizations/capability-matrix.md) | Every RFC capability with its status (Implemented and verified, Implemented incomplete, Prototype, Planned, Missing, Unknown) and the RFC acceptance scenarios A to H |
| [architecture-gap-analysis.md](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/architecture/crew-autonomous-organizations/architecture-gap-analysis.md) | The gaps ranked by what they block (S1 to S3) and the recommendation that closes each |
| [dependency-graph.md](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/architecture/crew-autonomous-organizations/dependency-graph.md) | What must exist before what, and the critical path |
| [crew-groups.md](crew-groups.md) | Several crews on one server: the revised answer to Q2, the word "group", the on-disk layout #805 to #807 and #685 build on (#804) |
| [routing.md](routing.md) | Routing by role, team or capability, the least-loaded pick, the join and fan-out limits, and the coordinator crewmate pattern (#702) |
| [crew-access.md](crew-access.md) | Who and what reaches a crew: one Access screen per server (version and update, devices, people), another computer approved from a device you trust, people as relay devices with roles that bundle the phone scopes, never SSH |
| [crew-members.md](crew-members.md) | People with a role on one server (#1254): members, the owner/operator/viewer roles, the one command-to-role table hostd enforces and `member_list` returns, how a paired device maps to a member, who a task and an audit line name, `Co-authored-by` for everyone who steered a task, rollback (what an older hostd does) |
| [resource-limits.md](resource-limits.md) | CPU, disk and heavy-job time per crewmate: weights first and a cap on request, `io.max` on the whole disk, the heavy queue bounded by the task's time, the cgroup tree and a leaf per task (#951), platforms, rollback (#710) |
| [capabilities.md](capabilities.md) | The capability registry, per-scope grants and external MCP servers (R7, #704): the versioned files, how a tool and a call are decided, how a server runs for an isolated crewmate (uid, network, secrets and the R8 seam), classification, audit, the screens and rollback |
| [secrets-broker.md](secrets-broker.md) | Leases instead of environment variables: delivery modes, the hook route and `atlas crew secret exec`, policy-decided and audited reads, revocation, scrub, storage at rest, rollback, R7 and the GitHub App (#705) |
| [hook-task-binding.md](hook-task-binding.md) | A hook call is the task that makes it: binding the caller of a hook route to its task through the spawn helper, so a sibling or a leftover cannot name another task's pane (#951) |
| [dry-run-evals.md](dry-run-evals.md) | Dry run without tokens or repositories: a scratch hostd with a dry-run engine, replay of recorded transcripts (versioned format), per-step policy and gate decisions as a diff of two runs, and the scenario suite A to H with per-scenario scores on a schedule (#708) |
| [engine-wrapper.md](engine-wrapper.md) | Codex and opencode tool calls through hostd's decision (R16, #713): the mechanism per engine, measured on codex 0.172.0 and opencode 2.0.16, what is covered and what is not, and why not a PATH shim |
| [organization-memory.md](organization-memory.md) | R3: scoped knowledge records with provenance, taint, a prompt budget and owner review (#699) |
| [organization.md](organization.md) | Teams, charters, `reports_to` and the org graph inside a group: the files, the policy composition, the API R3, R5 and R6 call (#698) |
| [audit-chain.md](audit-chain.md) | A hash chain per audit log (`prev_hash`), what the writer, rotation, restarts and an older hostd do to it, a verifier that names the line, one signing key per crew server, a signed one-file export that verifies offline, redaction before export, pins on the owner's machine (#711) |
| [recommended-architecture.md](recommended-architecture.md) | The smallest evolution, as recommendations with what exists, what is missing, why, dependencies, alternatives, risks and acceptance criteria |
| [goals.md](goals.md) | Goals with a metric, a review cadence and evidence: one file per goal, a review through the gate, a budget that pauses reviews with a card (#700) |
| [durable-approvals.md](durable-approvals.md) | R15 (#712): a held approval ends the run and the engine session resumes after the answer, even days later; measured on claude, codex, opencode and omp; what is persisted, re-classification, expiry, budgets, restart and rollback, fallbacks, W2 and R16 |
| [streaming-sync.md](streaming-sync.md) | R12 (#709): the reply as it is written (claude partial messages, measured at 12 characters per delta), one revision counter and `crew_sync` so a phone back after an hour reads a delta, told backpressure, old clients, and how R10's AG-UI stream is a projection of the same events |

| [agui.md](agui.md) | AG-UI both ways (R9 #706, R10 #707): an AG-UI agent as a crewmate and crewmate runs as an AG-UI stream, one event model; who executes a tool call and so what hostd can enforce, auth, scopes, redaction and rate limits of the stream, pinned 1.0 schema, measured against the official client (Q85 to Q89) |
| [implementation-sequence.md](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/architecture/crew-autonomous-organizations/implementation-sequence.md) | The phases of `1.5.0-alpha.29`, the end-to-end acceptance, and what follows |
| [open-questions.md](open-questions.md) | Decisions for the maintainer, with a default recommendation each |
| [architect.md](architect.md) | The organization architect (R6, #703): a crew proposed from a description or a repository, as a plan the owner reviews, rehearses and applies; what it may propose, what it can never apply |
| [digests.md](digests.md) | R4: digests and value reports from measured data: what is recorded today, what a digest may claim, cadence, delivery through the notification policy, scopes (R1 team through one resolver), the `--json` report (#701) |
| [adr/](adr/README.md) | Proposed architecture decisions |
| [rfc.md](rfc.md) | The RFC this baseline answers |

## Raw evidence

| Report | Scope |
|---|---|
| [research/audit-runtime-authority.md](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/architecture/crew-autonomous-organizations/research/audit-runtime-authority.md) | Host authority, security, durable execution, agent runtime (about 24 filtered test runs) |
| [research/audit-organization-work.md](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/architecture/crew-autonomous-organizations/research/audit-organization-work.md) | Organization model, delegation, triggers, goals, memory, reporting (about 330 tests run) |
| [research/audit-surfaces-ax.md](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/architecture/crew-autonomous-organizations/research/audit-surfaces-ax.md) | Desktop, mobile, agent experience, MCP, wire protocol, observability (413 Rust and 833 desktop tests run) |
| [research/dogfood-targets.md](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/architecture/crew-autonomous-organizations/research/dogfood-targets.md) | atlas, ac, zelvo and wi: stack, gate, deploy, secrets, risks and readiness for a crew |
| [research/study-ag-ui.md](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/architecture/crew-autonomous-organizations/research/study-ag-ui.md) | The AG-UI 1.0 protocol and how Atlas Crew maps onto it |
| [research/study-monocode.md](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/architecture/crew-autonomous-organizations/research/study-monocode.md) | Monocode's integrations, UI and UX, and the lessons for Crew |

Related: the earlier product study of OpenBot, n8n Nod and agentes.chat (PR #669, [`docs/studies/crew-agent-platforms/`](https://github.com/codeatlasdev/atlas/tree/76c4ef610278815ff0c54143a44ef05271ef291c/docs/studies/crew-agent-platforms)).

## How to use this folder

Each work item in the `1.5.0-alpha.29` milestone links to its recommendation here. When an item changes the design, update the recommendation in the same pull request. When a roadmap item starts, write its design note in this folder first, with the same seven fields.
