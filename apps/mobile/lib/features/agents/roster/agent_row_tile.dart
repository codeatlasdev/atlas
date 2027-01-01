import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/ui/agent_logo.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/route_page.dart';
import 'package:atlas_mobile/features/chat/chat_screen.dart';
import 'package:atlas_mobile/features/agents/agent_info.dart';
import 'package:atlas_mobile/features/agents/answer_approval.dart';
import 'package:atlas_mobile/features/agents/approval_banner.dart';
import 'package:atlas_mobile/features/agents/helpers_line.dart';
import 'package:atlas_mobile/features/agents/now.dart';
import 'package:atlas_mobile/features/agents/roster/roster.dart';
import 'package:atlas_mobile/features/agents/tree/now_strip.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_avatar.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart'
    show loadApprovalInput;

/// What [row] is doing, in words. With nothing told about the act, its state is all that is said.
NowAct rowAct(AppLocalizations l, AgentRow row) {
  final since = row.status.stateStartedAt;
  if (row.needsApproval) {
    return NowAct(
      l.mobile_inbox_attention_cards_waiting_approval,
      NowTone.needsYou,
      sinceMs: since,
    );
  }
  if (row.question) {
    return NowAct(
      l.mobile_inbox_attention_cards_asked_something,
      NowTone.needsYou,
      sinceMs: since,
    );
  }
  return switch (row.status.state) {
    'working' => NowAct(
      row.now ??
          (row.helpers.running > 0
              ? l.mobile_agents_tree_jobs_waiting(row.helpers.running)
              : l.mobile_agents_agent_info_working),
      NowTone.working,
      sinceMs: since,
    ),
    'done' => NowAct(
      l.mobile_agents_tree_now_strip_finished,
      NowTone.done,
      sinceMs: since,
    ),
    _ => NowAct(l.mobile_agents_agent_info_idle, NowTone.quiet, sinceMs: since),
  };
}

/// A profile's or a crewmate's name first, else the conversation's title, else the computer's name for it.
String rowTitle(AppLocalizations l, AgentRow row) =>
    row.name != null && (row.kind == AgentKind.crew || row.look != null)
    ? row.name!
    : agentTitle(l, row.status, historyTitle: row.title ?? row.name);

/// One agent: who, where, what it does now and since when, and its subagents as counts. One that asks
/// for permission is answered here.
class AgentRowTile extends ConsumerWidget {
  const AgentRowTile(this.row, {super.key, required this.away});
  final AgentRow row;

  /// Its computer is not connected: the row is what was last known, and nothing can be answered.
  final bool away;

  void _open(BuildContext context) =>
      pushScreen<void>(context, switch (row.kind) {
        AgentKind.chat => ChatScreen.chat(
          device: row.device,
          conversation: row.conversation!,
          title: rowTitle(context.l10n, row),
        ),
        AgentKind.crew => ChatScreen.crewmate(
          device: row.device,
          crewmateId: row.crewmate!,
        ),
        AgentKind.terminal => ChatScreen.terminal(
          device: row.device,
          paneKey: row.pane,
          initial: row.status,
          title: rowTitle(context.l10n, row),
        ),
      }, root: true);

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final theme = Theme.of(context).textTheme;
    final act = rowAct(l, row);
    final needs = row.group == AgentGroup.needsYou && !away;
    final canApprove =
        ref.watch(hostInfoProvider(row.device)).value?.canApprove ?? true;
    final approval = away || !canApprove ? null : row.approval;
    final answer = needs && approval == null;
    // Read as one thing: who, where, what it does and since when. The answer buttons stay their own.
    final spoken = [
      agentLabel(l, row.status.agent),
      rowTitle(l, row),
      ?row.project,
      row.device.name,
      act.text,
      if (!away) nowSince(l, act),
    ].where((s) => s.isNotEmpty).join(', ');
    return Opacity(
      opacity: away ? .6 : 1,
      child: AtlasCard(
        onTap: () => _open(context),
        // The answer button brings its own height: no padding under it.
        padding: EdgeInsets.fromLTRB(
          Space.md,
          Space.md,
          Space.md,
          answer ? 0 : Space.md,
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Semantics(
              container: true,
              button: true,
              label: spoken,
              onTap: () => _open(context),
              excludeSemantics: true,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  _Who(row),
                  const SizedBox(height: Space.sm),
                  _Act(act, away: away, needs: needs),
                ],
              ),
            ),
            if (row.status.state == 'done' && row.status.lastMessage != null)
              Padding(
                padding: const EdgeInsets.only(top: 2),
                child: Text(
                  row.status.lastMessage!,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: theme.bodySmall!.copyWith(color: c.muted),
                ),
              ),
            if (!row.helpers.isEmpty)
              Padding(
                padding: const EdgeInsets.only(top: Space.sm),
                child: HelpersLine(row.helpers),
              ),
            if (approval != null) ...[
              const SizedBox(height: Space.sm),
              ApprovalBanner(
                approval: approval,
                onAnswer: (allow) => answerAgentApproval(
                  context,
                  ref,
                  row.device,
                  approval,
                  allow,
                ),
                loadInput: (pane, req) =>
                    loadApprovalInput(ref, row.device, pane, req),
              ),
            ] else if (answer)
              Align(
                alignment: Alignment.centerLeft,
                child: TextButton(
                  style: TextButton.styleFrom(
                    padding: EdgeInsets.zero,
                    alignment: Alignment.centerLeft,
                    minimumSize: const Size(64, 48),
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  ),
                  onPressed: () => _open(context),
                  child: Text(l.mobile_inbox_attention_cards_answer),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

/// The agent, its session's title and where it runs.
class _Who extends StatelessWidget {
  const _Who(this.row);
  final AgentRow row;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final theme = Theme.of(context).textTheme;
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (row.kind == AgentKind.crew || row.look != null)
          Crewmate(
            seed: row.crewmate ?? row.pane,
            look: row.look,
            state: CrewState.idle,
            size: 28,
          )
        else
          AgentLogo(row.status.agent, size: 28),
        const SizedBox(width: Space.md),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                rowTitle(context.l10n, row),
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: theme.bodyLarge!.copyWith(fontWeight: FontWeight.w600),
              ),
              Text(
                [?row.project, ?row.worktree, row.device.name].join(' · '),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: theme.bodySmall!.copyWith(color: c.muted),
              ),
            ],
          ),
        ),
      ],
    );
  }
}

/// What it does now, and since when (not said of a computer that is away).
class _Act extends StatelessWidget {
  const _Act(this.act, {required this.away, required this.needs});
  final NowAct act;
  final bool away;
  final bool needs;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final theme = Theme.of(context).textTheme;
    final since = away ? '' : nowSince(context.l10n, act);
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Padding(
          padding: const EdgeInsets.only(top: Space.xs),
          child: StatusDot(
            color: nowColor(c, act.tone),
            pulse: act.running && !away,
            size: 8,
          ),
        ),
        const SizedBox(width: Space.xs),
        Expanded(
          child: Text(
            act.text,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: theme.bodyMedium!.copyWith(
              color: needs ? c.warning : c.text,
            ),
          ),
        ),
        if (since.isNotEmpty) ...[
          const SizedBox(width: Space.sm),
          Text(since, style: theme.bodySmall!.copyWith(color: c.muted)),
        ],
      ],
    );
  }
}
