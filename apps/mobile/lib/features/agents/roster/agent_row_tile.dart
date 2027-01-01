import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/ui/agent_logo.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/route_page.dart';
import 'package:atlas_mobile/features/chat/chat_screen.dart';
import 'package:atlas_mobile/features/agents/agent_info.dart';
import 'package:atlas_mobile/features/agents/now.dart';
import 'package:atlas_mobile/features/agents/roster/pins.dart';
import 'package:atlas_mobile/features/agents/roster/roster.dart';
import 'package:atlas_mobile/features/agents/tree/now_strip.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_avatar.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';

/// What [row] is doing, in words. With nothing told about the act, its state is all that is said.
NowAct rowAct(AppLocalizations l, AgentRow row, {bool away = false}) {
  final since = row.status.stateStartedAt;
  if (row.group == AgentGroup.ended) {
    return NowAct(l.mobile_chat_list_ended, NowTone.quiet, sinceMs: since);
  }
  if (away && row.status.state == 'working') {
    return NowAct(
      l.mobile_chat_last_seen_working,
      NowTone.quiet,
      sinceMs: since,
    );
  }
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

/// A row's key among every computer's: how it is pinned.
String rowKey(AgentRow row) => '${row.device.nodeId}/${row.pane}';

/// Opens the chat of [row].
void openRow(BuildContext context, AgentRow row) =>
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

/// Who it is on a tile of one size, so logos and crewmates line up, with a dot on the lower right edge while it
/// works or waits for the person.
class AgentFace extends StatelessWidget {
  const AgentFace(this.row, {super.key, required this.size, this.away = false});
  final AgentRow row;

  /// The tile's side.
  final double size;
  final bool away;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final tone = away
        ? null
        : switch (row.group) {
            AgentGroup.needsYou => c.warning,
            AgentGroup.working => c.accent,
            _ => null,
          };
    final face = size * .64;
    final dot = size * .24;
    return SizedBox.square(
      dimension: size,
      child: Stack(
        clipBehavior: Clip.none,
        children: [
          Positioned.fill(
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: c.raised,
                borderRadius: BorderRadius.circular(size * .3),
              ),
              child: Center(
                child: row.kind == AgentKind.crew || row.look != null
                    ? Crewmate(
                        seed: row.crewmate ?? row.pane,
                        look: row.look,
                        state: CrewState.idle,
                        size: face,
                      )
                    : AgentLogo(row.status.agent, size: face),
              ),
            ),
          ),
          if (tone != null)
            Positioned(
              right: -2,
              bottom: -2,
              child: Container(
                key: const ValueKey('face-mark'),
                width: dot + 3,
                height: dot + 3,
                decoration: BoxDecoration(
                  color: tone,
                  shape: BoxShape.circle,
                  border: Border.all(color: c.ground, width: 1.5),
                ),
              ),
            ),
        ],
      ),
    );
  }
}

/// How long since [atMs], in the one short form of the list (`5 min`, `2 h`, `3 d`).
String shortAge(AppLocalizations l, int atMs) {
  if (atMs <= 0) return '';
  final m = (DateTime.now().millisecondsSinceEpoch - atMs) ~/ 60000;
  if (m < 0) return '';
  if (m < 60) return l.mobile_agents_tab_age_min(m < 1 ? 1 : m);
  return m < 1440
      ? l.mobile_agents_tab_age_h(m ~/ 60)
      : l.mobile_agents_tab_age_d(m ~/ 1440);
}

/// The text of a name over the list: brighter than everything under it.
Color nameColor(AtlasColors c) => Color.lerp(c.text, Colors.white, .65)!;

/// What a screen reader hears of a row: who, where, what it does or asks and since when.
String _spoken(AppLocalizations l, AgentRow row, String said, bool away) {
  final act = rowAct(l, row, away: away);
  return [
    agentLabel(l, row.status.agent),
    rowTitle(l, row),
    ?row.project,
    ?row.worktree,
    row.device.name,
    if (said != act.text) act.text,
    said,
    if (!away) nowSince(l, act),
  ].where((s) => s.isNotEmpty).join(', ');
}

/// One agent in one row: its face, its name, the last thing said and when. The whole row opens it; a question
/// or a permission is answered there. A long press pins it.
class AgentRowTile extends ConsumerWidget {
  const AgentRowTile(
    this.row, {
    super.key,
    required this.away,
    this.trailing,
    this.showProject = false,
  });

  /// The list holds several projects: the quiet line says which.
  final bool showProject;
  final AgentRow row;

  /// Its computer is not connected: the row is what was last known.
  final bool away;

  /// The button that folds the agents it started.
  final Widget? trailing;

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

  /// What it asks, else what it is doing, else the last thing it said.
  String _lastWords(WidgetRef ref, AppLocalizations l) {
    // Never what it "is doing" when that cannot be known.
    final stale = away && row.status.state == 'working';
    final words = [
      if (row.group == AgentGroup.ended || stale)
        rowAct(l, row, away: away).text,
      if (row.group == AgentGroup.needsYou) _asked(ref),
      if (row.group == AgentGroup.needsYou) rowAct(l, row).text,
      if (row.group == AgentGroup.working && !stale) row.now,
      row.said,
      row.status.prompt,
    ].map((s) => s?.replaceAll(RegExp(r'\s*\n\s*'), ' ').trim() ?? '');
    return words.firstWhere((s) => s.isNotEmpty, orElse: () => '');
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final theme = Theme.of(context).textTheme;
    final needs = row.group == AgentGroup.needsYou && !away;
    final last = _lastWords(ref, l);
    final said = [
      if (showProject) ?row.project,
      if (last.isNotEmpty) last,
    ].join(' · ');
    final since = away ? '' : shortAge(l, row.status.stateStartedAt);
    final key = rowKey(row);
    final pinned = ref.watch(pinsProvider).contains(key);
    return Opacity(
      opacity: away ? .6 : 1,
      child: Row(
        children: [
          Expanded(
            child: Semantics(
              container: true,
              button: true,
              label: _spoken(l, row, said, away),
              onTap: () => openRow(context, row),
              onLongPressHint: pinned
                  ? l.mobile_agents_tab_unpin
                  : l.mobile_agents_tab_pin,
              onLongPress: () => ref.read(pinsProvider.notifier).toggle(key),
              excludeSemantics: true,
              child: InkWell(
                onTap: () => openRow(context, row),
                onLongPress: () {
                  HapticFeedback.mediumImpact();
                  ref.read(pinsProvider.notifier).toggle(key);
                },
                child: Padding(
                  padding: EdgeInsets.fromLTRB(
                    Space.lg,
                    Space.md,
                    trailing == null ? Space.lg : Space.xs,
                    Space.md,
                  ),
                  child: Row(
                    children: [
                      AgentFace(row, size: 44, away: away),
                      const SizedBox(width: Space.md),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Row(
                              crossAxisAlignment: CrossAxisAlignment.baseline,
                              textBaseline: TextBaseline.alphabetic,
                              children: [
                                Expanded(
                                  child: Text(
                                    rowTitle(l, row),
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: theme.bodyMedium!.copyWith(
                                      color: nameColor(c),
                                      fontWeight: FontWeight.w700,
                                    ),
                                  ),
                                ),
                                if (since.isNotEmpty) ...[
                                  const SizedBox(width: Space.sm),
                                  Text(
                                    since,
                                    style: theme.bodySmall!.copyWith(
                                      color: c.muted,
                                    ),
                                  ),
                                ],
                              ],
                            ),
                            if (said.isNotEmpty)
                              Text(
                                said,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: theme.bodyMedium!.copyWith(
                                  color: needs
                                      ? c.warning
                                      : Color.lerp(c.faint, c.muted, .35),
                                ),
                              ),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
          ?trailing,
        ],
      ),
    );
  }
}

/// A pinned agent: its face, big, over its name.
class PinnedFace extends ConsumerWidget {
  const PinnedFace(this.row, {super.key, required this.away});
  final AgentRow row;
  final bool away;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final key = rowKey(row);
    void unpin() => ref.read(pinsProvider.notifier).toggle(key);
    return Opacity(
      opacity: away ? .6 : 1,
      child: Semantics(
        container: true,
        button: true,
        label: _spoken(l, row, rowAct(l, row).text, away),
        onTap: () => openRow(context, row),
        onLongPressHint: l.mobile_agents_tab_unpin,
        onLongPress: unpin,
        excludeSemantics: true,
        child: InkWell(
          borderRadius: BorderRadius.circular(Space.radiusSm),
          onTap: () => openRow(context, row),
          onLongPress: () {
            HapticFeedback.mediumImpact();
            unpin();
          },
          child: SizedBox(
            width: 84 * MediaQuery.textScalerOf(context).scale(1).clamp(1, 1.6),
            child: Padding(
              padding: const EdgeInsets.symmetric(vertical: Space.sm),
              child: Column(
                children: [
                  AgentFace(row, size: 64, away: away),
                  const SizedBox(height: Space.sm),
                  Text(
                    rowTitle(l, row),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    textAlign: TextAlign.center,
                    style: Theme.of(context).textTheme.bodySmall,
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
