/// A task's steps in a crewmate bubble: grouped phases, each a short list of step phrases.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/crew_text.dart';
import 'package:atlas_mobile/features/crew/steps.dart';
import 'package:atlas_mobile/core/wall_clock.dart';

// ── Step groups view ──────────────────────────────────────────────────────────

class StepGroupsView extends StatelessWidget {
  const StepGroupsView({
    super.key,
    required this.groups,
    required this.running,
    required this.startedAt,
    required this.expanded,
    required this.onToggle,
  });

  final List<StepGroup<CrewmateStep>> groups;
  final bool running;
  final int? startedAt;
  final bool expanded;
  final VoidCallback onToggle;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    if (groups.isEmpty) {
      return Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (running) ...[
            SizedBox.square(
              dimension: 12,
              child: CircularProgressIndicator(strokeWidth: 2, color: c.accent),
            ),
            const SizedBox(width: Space.sm),
          ],
          Flexible(
            child: Text(
              running
                  ? (startedAt != null
                        ? l.mobile_crew_chat_steps_working_for(
                            crewElapsed(startedAt!, wallClock()),
                          )
                        : l.mobile_crew_chat_steps_working)
                  : l.mobile_crew_chat_steps_done,
              style: Theme.of(context).textTheme.titleMedium!.copyWith(
                color: running ? c.accent : c.muted,
                fontWeight: FontWeight.w400,
              ),
            ),
          ),
        ],
      );
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (running) ...[
          Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              SizedBox.square(
                dimension: 12,
                child: CircularProgressIndicator(
                  strokeWidth: 2,
                  color: c.accent,
                ),
              ),
              const SizedBox(width: Space.sm),
              Flexible(
                child: Text(
                  startedAt != null
                      ? l.mobile_crew_chat_steps_working_for(
                          crewElapsed(startedAt!, wallClock()),
                        )
                      : l.mobile_crew_chat_steps_working,
                  style: Theme.of(context).textTheme.titleMedium!
                      .copyWith(color: c.accent, fontWeight: FontWeight.w400),
                ),
              ),
            ],
          ),
          const SizedBox(height: Space.sm),
        ],
        for (var gi = 0; gi < groups.length; gi++) ...[
          _StepGroupRow(
            group: groups[gi],
            isLast: gi == groups.length - 1,
            running: running,
            expanded: expanded,
            onToggle: onToggle,
          ),
          if (gi < groups.length - 1) const SizedBox(height: Space.xs),
        ],
      ],
    );
  }
}

// ── One step group row ────────────────────────────────────────────────────────

class _StepGroupRow extends StatelessWidget {
  const _StepGroupRow({
    required this.group,
    required this.isLast,
    required this.running,
    required this.expanded,
    required this.onToggle,
  });

  final StepGroup<CrewmateStep> group;
  final bool isLast;
  final bool running;
  final bool expanded;
  final VoidCallback onToggle;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final title =
        group.title ??
        (running ? null : l.mobile_crew_chat_steps_title_default);

    if (group.done) {
      // Finished group: '✓ Title · N steps', tap to expand.
      return GestureDetector(
        onTap: onToggle,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(Icons.check_circle_outline, size: 13, color: c.success),
                const SizedBox(width: Space.xs),
                Flexible(
                  child: Text(
                    title != null
                        ? l.mobile_crew_chat_steps_titled(
                            title,
                            l.mobile_crew_chat_steps_count(group.steps.length),
                          )
                        : l.mobile_crew_chat_steps_count(group.steps.length),
                    style: Theme.of(context).textTheme.bodySmall!
                        .copyWith(color: c.muted),
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                const SizedBox(width: 2),
                Icon(
                  expanded
                      ? Icons.keyboard_arrow_up
                      : Icons.keyboard_arrow_down,
                  size: 14,
                  color: c.faint,
                ),
              ],
            ),
            if (expanded) ...[
              const SizedBox(height: Space.xs),
              _StepList(steps: group.steps),
            ],
          ],
        ),
      );
    }

    // Current (open) group: title + last 6 steps, '+N earlier' if more.
    const kMax = 6;
    final shown = group.steps.length > kMax
        ? group.steps.sublist(group.steps.length - kMax)
        : group.steps;
    final earlier = group.steps.length - shown.length;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (title != null) ...[
          Text(
            title,
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(fontWeight: FontWeight.w600, color: c.muted),
          ),
          const SizedBox(height: Space.xs),
        ],
        if (earlier > 0) ...[
          Text(
            l.mobile_crew_chat_steps_earlier(earlier),
            style: Theme.of(context).textTheme.labelSmall!
                .copyWith(color: c.muted, fontStyle: FontStyle.italic),
          ),
          const SizedBox(height: 2),
        ],
        _StepList(steps: shown),
      ],
    );
  }
}

// ── Step list ─────────────────────────────────────────────────────────────────

class _StepList extends StatelessWidget {
  const _StepList({required this.steps});
  final List<CrewmateStep> steps;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        for (final step in steps)
          Padding(
            padding: const EdgeInsets.only(bottom: 2),
            child: Text(
              '· ${stepPhrase(context.l10n, step.text)}',
              style: Theme.of(context).textTheme.bodySmall!.copyWith(
                color: c.muted,
                fontFamily: 'Menlo',
                fontFamilyFallback: const [
                  // i18n-ignore: a font family name
                  'SF Mono',
                  // i18n-ignore: font family name
                  'RobotoMono',
                  'monospace',
                ],
              ),
            ),
          ),
      ],
    );
  }
}
