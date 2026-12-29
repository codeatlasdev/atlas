/// Subagents as counts, a dot of its colour before each: the same words on the chat and on the Agents tab.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

class HelperCounts {
  const HelperCounts({
    this.running = 0,
    this.waiting = 0,
    this.done = 0,
    this.failed = 0,
  });
  final int running;
  final int waiting;
  final int done;
  final int failed;

  bool get isEmpty => running + waiting + done + failed == 0;

  factory HelperCounts.fromJson(Map<String, dynamic>? j) => HelperCounts(
    running: (j?['running'] as num?)?.toInt() ?? 0,
    waiting: (j?['waiting'] as num?)?.toInt() ?? 0,
    done: (j?['done'] as num?)?.toInt() ?? 0,
    failed: (j?['failed'] as num?)?.toInt() ?? 0,
  );

  @override
  bool operator ==(Object other) =>
      other is HelperCounts &&
      other.running == running &&
      other.waiting == waiting &&
      other.done == done &&
      other.failed == failed;

  @override
  int get hashCode => Object.hash(running, waiting, done, failed);
}

class HelpersLine extends StatelessWidget {
  const HelpersLine(this.counts, {super.key});
  final HelperCounts counts;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    Widget part(Color color, String text) => Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Container(
          width: 6,
          height: 6,
          decoration: BoxDecoration(color: color, shape: BoxShape.circle),
        ),
        const SizedBox(width: Space.xs),
        Flexible(
          child: Text(
            text,
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
        ),
      ],
    );
    return Wrap(
      spacing: Space.md,
      runSpacing: 2,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        Text(
          l.mobile_agents_tab_subagents,
          style: Theme.of(context).textTheme.bodySmall!
              .copyWith(color: c.muted, fontWeight: FontWeight.w700),
        ),
        if (counts.running > 0)
          part(c.accent, l.mobile_agents_tab_count_working(counts.running)),
        if (counts.waiting > 0)
          part(c.warning, l.mobile_agents_tab_count_waiting(counts.waiting)),
        if (counts.failed > 0)
          part(c.error, l.mobile_agents_tab_count_failed(counts.failed)),
        if (counts.done > 0)
          part(c.success, l.mobile_agents_tab_count_done(counts.done)),
      ],
    );
  }
}
