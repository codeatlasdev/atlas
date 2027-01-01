/// What needs a person, across every crewmate (N2): calls held for an answer, questions, parked cards, budget stops
/// and failed tasks, oldest first, each with how long it has waited and what answering means. Tapping an entry
/// opens its crewmate's chat at the task, where the answer is given. An entry clears when answered (hostd pushes it).
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/protocol/crew_people.dart';
import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/text_scale.dart';
import 'package:atlas_mobile/features/crew/people/people_provider.dart';
import 'package:atlas_mobile/features/crew/run/attention_text.dart';
import 'package:atlas_mobile/features/crew/run/crew_run_provider.dart';
import 'package:atlas_mobile/features/crew/run/merge_ready_rows.dart';

enum AttentionScope { mine, everyone }

/// What is for [me] among [items] of one server: an entry that says nobody's (an older server) is everybody's.
List<AttentionItem> mineOf(
  List<AttentionItem> items,
  Map<String, String?> me,
) => [
  for (final i in items)
    if (i.entry.forMember == null || i.entry.forMember == me[i.device.nodeId])
      i,
];

class AttentionScreen extends ConsumerStatefulWidget {
  const AttentionScreen({super.key});

  @override
  ConsumerState<AttentionScreen> createState() => _AttentionScreenState();
}

class _AttentionScreenState extends ConsumerState<AttentionScreen> {
  AttentionScope? _picked;

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    final all = ref.watch(crewAttentionAllProvider);
    // On a server with members every entry says whose it is (#1316): Mine is what only this person's answer settles, Everyone
    // what waits for any member. An operator starts on Mine; the owner, who is the last to be asked, on Everyone.
    final owned = all.items.where((i) => i.entry.forMember != null);
    final devices = {for (final i in owned) i.device.nodeId: i.device};
    final people = <String, CrewPeople?>{
      for (final d in devices.values)
        d.nodeId: ref.watch(crewPeopleProvider(d)).value,
    };
    final scope =
        _picked ??
        (people.values.any((p) => p?.myRole == CrewRole.operator)
            ? AttentionScope.mine
            : AttentionScope.everyone);
    final mine = scope == AttentionScope.mine && owned.isNotEmpty;
    final shown = mine
        ? mineOf(all.items, {
            for (final e in people.entries) e.key: e.value?.me,
          })
        : all.items;
    return Scaffold(
      appBar: AppBar(title: Text(l10n.mobile_crew_run_needs_you)),
      body: Column(
        children: [
          if (owned.isNotEmpty)
            Padding(
              padding: const EdgeInsets.fromLTRB(
                Space.md,
                Space.sm,
                Space.md,
                0,
              ),
              child: Semantics(
                label: l10n.mobile_crew_people_filter_label,
                // At the accessibility text sizes the two segments cannot share a row: a word breaks mid-letter
                // ("Everyon" / "e"). Each choice then takes the row it needs.
                child: isLargeText(context)
                    ? Wrap(
                        spacing: Space.sm,
                        runSpacing: Space.xs,
                        children: [
                          for (final (value, label) in [
                            (
                              AttentionScope.mine,
                              l10n.mobile_crew_people_filter_mine,
                            ),
                            (
                              AttentionScope.everyone,
                              l10n.mobile_crew_people_filter_everyone,
                            ),
                          ])
                            ChoiceChip(
                              label: Text(label),
                              selected: scope == value,
                              onSelected: (_) =>
                                  setState(() => _picked = value),
                            ),
                        ],
                      )
                    : SegmentedButton<AttentionScope>(
                        showSelectedIcon: false,
                        segments: [
                          ButtonSegment(
                            value: AttentionScope.mine,
                            label: Text(l10n.mobile_crew_people_filter_mine),
                          ),
                          ButtonSegment(
                            value: AttentionScope.everyone,
                            label: Text(
                              l10n.mobile_crew_people_filter_everyone,
                            ),
                          ),
                        ],
                        selected: {scope},
                        onSelectionChanged: (s) =>
                            setState(() => _picked = s.first),
                      ),
              ),
            ),
          Expanded(
            child: AttentionList(
              all: (items: shown, loading: all.loading, error: all.error),
              onRetry: () => ref.invalidate(crewAttentionProvider),
              people: people,
              everyone: scope == AttentionScope.everyone,
              mineEmpty: mine,
              onOpen: (item) => context.push(
                '/crew/${item.device.nodeId}/${item.entry.crewmateId}',
                extra: {
                  'device': item.device,
                  'scrollToTaskId': item.entry.taskId,
                },
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// The list and its states: loading, error (with a retry), empty (with what shows up here), the entries.
class AttentionList extends StatelessWidget {
  const AttentionList({
    super.key,
    required this.all,
    required this.onRetry,
    required this.onOpen,
    this.people = const {},
    this.everyone = false,
    this.mineEmpty = false,
  });

  final ({List<AttentionItem> items, bool loading, Object? error}) all;

  /// The people of each computer that listed entries for a member (by node id), to name who asked and who it is for.
  final Map<String, CrewPeople?> people;

  /// The list shows everyone's entries: each says who it is for.
  final bool everyone;

  /// The list is the Mine filter: an empty one says so, and where the rest is.
  final bool mineEmpty;
  final VoidCallback onRetry;
  final void Function(AttentionItem) onOpen;

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    final items = all.items;
    if (items.isEmpty) {
      if (all.error != null) {
        final why = Problem.brief(l10n, all.error!);
        return ProblemView(
          problem: Problem(
            title: l10n.mobile_crew_run_attention_error,
            message: why.message,
            steps: why.steps,
            reason: why.reason,
            details: why.details,
          ),
          onRetry: onRetry,
        );
      }
      if (all.loading) {
        return Center(
          child: Semantics(
            label: l10n.mobile_crew_run_loading,
            child: const CircularProgressIndicator(),
          ),
        );
      }
      return EmptyState(
        title: mineEmpty
            ? l10n.mobile_crew_people_filter_mine_empty
            : l10n.mobile_crew_run_attention_empty,
        message: mineEmpty
            ? l10n.mobile_crew_people_filter_mine_empty_hint
            : l10n.mobile_crew_run_attention_empty_hint,
      );
    }
    return ListView.separated(
      padding: const EdgeInsets.all(Space.md),
      itemCount: items.length,
      separatorBuilder: (_, _) => const SizedBox(height: Space.sm),
      itemBuilder: (_, i) {
        final tile = AttentionTile(
          item: items[i],
          onTap: () => onOpen(items[i]),
          people: people[items[i].device.nodeId],
          everyone: everyone,
        );
        return items[i].entry.prs.isEmpty
            ? tile
            : Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  tile,
                  MergeReadyRows(item: items[i]),
                ],
              );
      },
    );
  }
}

class AttentionTile extends StatelessWidget {
  const AttentionTile({
    super.key,
    required this.item,
    required this.onTap,
    this.people,
    this.everyone = false,
  });

  final AttentionItem item;
  final VoidCallback onTap;
  final CrewPeople? people;
  final bool everyone;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l10n = context.l10n;
    final t = Theme.of(context).textTheme;
    final e = item.entry;
    final waiting = l10n.mobile_crew_run_attention_waiting(
      attentionAge(e.age(item.readAt, DateTime.now())),
    );
    final what = attentionTitle(l10n, e);
    final means = [
      answerMeaning(l10n, e),
      attentionWho(l10n, e, people, everyone),
    ].whereType<String>().where((s) => s.isNotEmpty).join(' · ');
    return Semantics(
      container: true,
      button: true,
      label:
          '${e.crewmateName}: $what${means.isEmpty ? '' : ', $means'}, $waiting',
      onTap: onTap,
      child: ExcludeSemantics(
        child: Material(
          color: c.raised,
          borderRadius: BorderRadius.circular(Space.radius),
          child: InkWell(
            borderRadius: BorderRadius.circular(Space.radius),
            onTap: onTap,
            child: Padding(
              padding: const EdgeInsets.all(Space.md),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Expanded(
                        child: Text(
                          e.crewmateName,
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                          style: t.titleSmall!.copyWith(
                            color: c.text,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ),
                      // At the largest text size the age took the whole row and left the name no room: it wraps inside
                      // 40% of the card instead, and the name keeps the rest.
                      ConstrainedBox(
                        constraints: BoxConstraints(
                          maxWidth: MediaQuery.sizeOf(context).width * 0.4,
                        ),
                        child: Text(
                          waiting,
                          style: t.bodySmall!.copyWith(color: c.muted),
                        ),
                      ),
                      Icon(
                        Icons.chevron_right_rounded,
                        size: 18,
                        color: c.muted,
                      ),
                    ],
                  ),
                  const SizedBox(height: 2),
                  Text(
                    what,
                    style: t.bodyMedium!.copyWith(
                      color: e.kind == AttentionKind.failed ? c.error : c.text,
                    ),
                  ),
                  if (means.isNotEmpty)
                    Text(means, style: t.bodySmall!.copyWith(color: c.muted)),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
