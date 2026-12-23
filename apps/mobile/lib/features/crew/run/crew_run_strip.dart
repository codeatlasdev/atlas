/// "Working · N" across every crewmate of every crew server (N2): who is working right now and what each is in the
/// middle of (the call that runs, from the run events), plus a chip with how many things wait for a person that opens
/// the attention list. It answers "what is my crew doing right now". Shows nothing while nobody works and nothing
/// waits.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/run/crew_run_provider.dart';

class CrewRunStrip extends ConsumerStatefulWidget {
  const CrewRunStrip({super.key, required this.entries, required this.onOpen});

  /// Every crewmate the Crew tab lists.
  final List<CrewEntry> entries;
  final void Function(CrewEntry) onOpen;

  /// Rows listed when it is open.
  static const maxRows = 4;

  @override
  ConsumerState<CrewRunStrip> createState() => _CrewRunStripState();
}

class _CrewRunStripState extends ConsumerState<CrewRunStrip> {
  bool _open = false;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l10n = context.l10n;
    final t = Theme.of(context).textTheme;
    final working = [
      for (final e in widget.entries)
        if (e.crewmate.state == 'working' && e.crewmate.runningTask != null) e,
    ];
    final waiting = ref.watch(
      crewAttentionAllProvider.select(
        (a) => a.items.where((i) => i.entry.asks).length,
      ),
    );
    if (working.isEmpty && waiting == 0) return const SizedBox.shrink();
    return Padding(
      padding: const EdgeInsets.fromLTRB(Space.lg, Space.sm, Space.lg, 0),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          // Wraps: at a large text size the group and the chip do not share one line, the chip drops under it.
          Wrap(
            alignment: WrapAlignment.spaceBetween,
            crossAxisAlignment: WrapCrossAlignment.center,
            runSpacing: Space.xs,
            children: [
              if (working.isNotEmpty)
                Semantics(
                  button: true,
                  expanded: _open,
                  label: l10n.mobile_crew_run_working_group,
                  child: InkWell(
                    onTap: () => setState(() => _open = !_open),
                    child: ExcludeSemantics(
                      child: Padding(
                        padding: const EdgeInsets.symmetric(vertical: Space.xs),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Container(
                              width: 7,
                              height: 7,
                              decoration: BoxDecoration(
                                color: c.accent,
                                shape: BoxShape.circle,
                              ),
                            ),
                            const SizedBox(width: Space.sm),
                            Flexible(
                              child: Text(
                                l10n.mobile_crew_run_working_label(
                                  working.length,
                                ),
                                style: t.titleSmall!.copyWith(
                                  color: c.text,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                            ),
                            Icon(
                              _open
                                  ? Icons.expand_less_rounded
                                  : Icons.expand_more_rounded,
                              size: 18,
                              color: c.muted,
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
              if (waiting > 0)
                Semantics(
                  button: true,
                  child: ActionChip(
                    label: Text(l10n.mobile_crew_run_needs_you_count(waiting)),
                    onPressed: () => context.push('/crew/attention'),
                  ),
                ),
            ],
          ),
          if (_open)
            for (final e in working.take(CrewRunStrip.maxRows))
              _WorkingRow(entry: e, onOpen: () => widget.onOpen(e)),
          if (_open && working.length > CrewRunStrip.maxRows)
            Padding(
              padding: const EdgeInsets.only(top: Space.xs),
              child: Text(
                l10n.mobile_crew_run_working_more(
                  working.length - CrewRunStrip.maxRows,
                ),
                style: t.bodySmall!.copyWith(color: c.muted),
              ),
            ),
        ],
      ),
    );
  }
}

class _WorkingRow extends ConsumerWidget {
  const _WorkingRow({required this.entry, required this.onOpen});

  final CrewEntry entry;
  final VoidCallback onOpen;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = AtlasColors.of(context);
    final l10n = context.l10n;
    final t = Theme.of(context).textTheme;
    final run = ref.watch(
      crewRunProvider(entry.device)
          .select((m) => m[entry.crewmate.runningTask?.id]),
    );
    final row = run?.current;
    final activity = row == null
        ? l10n.mobile_crew_run_thinking
        : '${row.tool}${row.summary == null ? '' : ' ${row.summary}'}';
    return Semantics(
      button: true,
      label: l10n.mobile_crew_run_working_open(entry.crewmate.name),
      child: InkWell(
        onTap: onOpen,
        child: ExcludeSemantics(
          child: Padding(
            padding: const EdgeInsets.symmetric(vertical: 4),
            child: Row(
              children: [
                Flexible(
                  child: Text(
                    entry.crewmate.name,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: t.bodyMedium!.copyWith(
                      color: c.text,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
                const SizedBox(width: Space.sm),
                Flexible(
                  child: Text(
                    activity,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: t.bodySmall!.copyWith(color: c.muted),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
