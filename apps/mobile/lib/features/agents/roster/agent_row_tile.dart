import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/ui/agent_logo.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/route_page.dart';
import 'package:atlas_mobile/core/ui/text_scale.dart';
import 'package:atlas_mobile/features/chat/chat_screen.dart';
import 'package:atlas_mobile/features/agents/agent_info.dart';
import 'package:atlas_mobile/features/agents/helpers_line.dart';
import 'package:atlas_mobile/features/agents/now.dart';
import 'package:atlas_mobile/features/agents/roster/roster.dart';
import 'package:atlas_mobile/features/agents/tree/now_strip.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_avatar.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';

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

/// One agent in a few lines: who and since when, what it does now or what it asks, and where. The whole row opens
/// it; a question or a permission is answered there.
class AgentRowTile extends ConsumerWidget {
  const AgentRowTile(this.row, {super.key, required this.away, this.trailing});
  final AgentRow row;

  /// Its computer is not connected: the row is what was last known.
  final bool away;

  /// The button that folds the agents it started.
  final Widget? trailing;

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

  /// The question or the call itself; null where nothing says it.
  String? _asked(WidgetRef ref) {
    if (row.approval case final a?) return callLine(a.toolName, a.toolInput);
    if (row.ask case final asked?) return asked;
    if (row.kind == AgentKind.chat && !away) {
      return ref
          .watch(
            waitingChatProvider((
              row.device,
              row.conversation!,
              row.status.stateStartedAt,
            )),
          )
          .value;
    }
    if (row.question && row.kind == AgentKind.terminal) {
      return row.status.lastMessage ?? row.status.prompt;
    }
    return null;
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final theme = Theme.of(context).textTheme;
    final act = rowAct(l, row);
    final needs = row.group == AgentGroup.needsYou && !away;
    final asked = row.group == AgentGroup.needsYou ? _asked(ref) : null;
    final said = asked?.trim().isNotEmpty ?? false
        ? asked!.trim().replaceAll(RegExp(r'\s*\n\s*'), ' ')
        : row.status.state == 'done' && row.status.lastMessage != null
        ? '${act.text} · ${row.status.lastMessage!.replaceAll('\n', ' ')}'
        : act.text;
    final since = away ? '' : nowSince(l, act);
    final where = [?row.project, ?row.worktree, row.device.name].join(' · ');
    // Read as one thing: who, where, what it does or asks and since when.
    final spoken = [
      agentLabel(l, row.status.agent),
      rowTitle(l, row),
      ...where.split(' · '),
      if (said != act.text) act.text,
      said,
      since,
    ].where((s) => s.isNotEmpty).join(', ');
    final small = theme.bodySmall!;
    // The dot sits in the middle of its line's height, whatever the text size.
    final line =
        MediaQuery.textScalerOf(context).scale(small.fontSize ?? 12) *
        (small.height ?? 1.25);
    return Opacity(
      opacity: away ? .6 : 1,
      child: AtlasCard(
        onTap: () => _open(context),
        padding: EdgeInsets.fromLTRB(
          Space.md,
          Space.sm,
          trailing == null ? Space.md : 0,
          Space.sm,
        ),
        child: Row(
          children: [
            Expanded(
              child: Semantics(
                container: true,
                button: true,
                label: spoken,
                onTap: () => _open(context),
                excludeSemantics: true,
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    if (row.kind == AgentKind.crew || row.look != null)
                      Crewmate(
                        seed: row.crewmate ?? row.pane,
                        look: row.look,
                        state: CrewState.idle,
                        size: 24,
                      )
                    else
                      AgentLogo(row.status.agent, size: 24),
                    const SizedBox(width: Space.md),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Row(
                            // The time stays on the title's first line.
                            crossAxisAlignment: CrossAxisAlignment.baseline,
                            textBaseline: TextBaseline.alphabetic,
                            children: [
                              Expanded(
                                child: Text(
                                  rowTitle(l, row),
                                  maxLines: isLargeText(context) ? 2 : 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: theme.bodyMedium!.copyWith(
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                              ),
                              if (since.isNotEmpty) ...[
                                const SizedBox(width: Space.sm),
                                Text(
                                  since,
                                  style: small.copyWith(color: c.muted),
                                ),
                              ],
                            ],
                          ),
                          Row(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Padding(
                                padding: EdgeInsets.only(
                                  top: math.max(0, (line - 7) / 2),
                                  right: Space.xs,
                                ),
                                child: StatusDot(
                                  color: nowColor(c, act.tone),
                                  pulse: act.running && !away,
                                  size: 7,
                                ),
                              ),
                              Expanded(
                                child: Text(
                                  said,
                                  maxLines: needs ? 2 : 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: small.copyWith(
                                    color: needs ? c.warning : c.text,
                                  ),
                                ),
                              ),
                            ],
                          ),
                          Text(
                            where,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: small.copyWith(color: c.muted),
                          ),
                          if (!row.helpers.isEmpty) HelpersLine(row.helpers),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
            ?trailing,
          ],
        ),
      ),
    );
  }
}
