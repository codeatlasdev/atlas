/// The mark of a task that only looks, and the switch that makes the next one so: the eye and "Read-only", with hostd's rule as its hint.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

/// A small outlined chip on a read-only task: neutral, never a warning colour (it says what the run may not do, not that
/// something is wrong). [onAccent]: drawn on the accent bubble of your own message.
class ReadOnlyChip extends StatelessWidget {
  const ReadOnlyChip({super.key, this.onAccent = false});

  final bool onAccent;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final color = onAccent ? c.onAccent.withValues(alpha: .8) : c.muted;
    return Semantics(
      label: l.mobile_crew_chat_read_only,
      hint: l.mobile_crew_chat_read_only_tip,
      excludeSemantics: true,
      child: Container(
        key: const ValueKey('read-only-chip'),
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
        decoration: BoxDecoration(
          borderRadius: BorderRadius.circular(999),
          border: Border.all(color: color.withValues(alpha: .5)),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.visibility_outlined, size: 12, color: color),
            const SizedBox(width: 4),
            Flexible(
              child: Text(
                l.mobile_crew_chat_read_only,
                style: Theme.of(context).textTheme.bodySmall!.copyWith(
                  color: color,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Under a finished read-only task that hostd refused calls: what happened and the one way past it. Never a silent upgrade:
/// the owner presses "Run again with changes allowed" and a new task goes, allowed to change things.
class ReadOnlyRefusedCard extends StatelessWidget {
  const ReadOnlyRefusedCard({
    super.key,
    required this.refused,
    required this.onRunAgain,
  });

  final int refused;
  final VoidCallback onRunAgain;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    return Container(
      key: const ValueKey('read-only-refused'),
      margin: const EdgeInsets.only(top: Space.xs, right: 48),
      padding: const EdgeInsets.all(Space.md),
      decoration: BoxDecoration(
        color: c.raised,
        borderRadius: BorderRadius.circular(16),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            l.mobile_crew_chat_read_only_refused(refused),
            style: Theme.of(context).textTheme.bodyMedium!.copyWith(
              color: c.muted,
              height: 1.4,
            ),
          ),
          const SizedBox(height: Space.sm),
          FilledButton.tonal(
            onPressed: onRunAgain,
            child: Text(l.mobile_crew_chat_read_only_run_again),
          ),
        ],
      ),
    );
  }
}
