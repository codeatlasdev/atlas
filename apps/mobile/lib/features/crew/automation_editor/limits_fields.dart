import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/automation_editor/automation_draft.dart';
import 'package:atlas_mobile/features/crew/automation_editor/field_label.dart';

/// The optional limits of an automation, shared by every kind: a wait between runs, a cap per hour, what a schedule
/// or an interval does about runs missed while the server was off, and whether a run may end quietly.
class LimitsFields extends StatelessWidget {
  const LimitsFields({super.key, required this.draft, required this.onChanged});

  final AutomationDraft draft;
  final VoidCallback onChanged;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    Widget number(TextEditingController controller, String label) => Expanded(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          FieldLabel(label),
          const SizedBox(height: Space.sm),
          TextField(
            controller: controller,
            keyboardType: TextInputType.number,
            decoration: InputDecoration(
              hintText: l.mobile_crew_limits_none,
              hintStyle: TextStyle(color: c.faint),
              isDense: true,
            ),
            onChanged: (_) => onChanged(),
          ),
        ],
      ),
    );

    final missedLabels = {
      MissedPolicy.runOnce: l.mobile_crew_limits_missed_run_once,
      MissedPolicy.skip: l.mobile_crew_limits_missed_skip,
      MissedPolicy.catchUp: l.mobile_crew_limits_missed_catch_up,
    };
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        FieldLabel(l.mobile_crew_limits_title),
        const SizedBox(height: Space.sm),
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            number(draft.cooldownMinutes, l.mobile_crew_limits_cooldown),
            const SizedBox(width: Space.md),
            number(draft.maxPerHour, l.mobile_crew_limits_per_hour),
          ],
        ),
        if (draft.hasMissedPolicy) ...[
          const SizedBox(height: Space.md),
          FieldLabel(l.mobile_crew_limits_missed),
          const SizedBox(height: Space.sm),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              for (final e in missedLabels.entries)
                ChoiceChip(
                  label: Text(
                    e.value,
                    style: Theme.of(context).textTheme.bodySmall!.copyWith(
                      color: c.text,
                    ),
                  ),
                  selected: draft.missed == e.key,
                  onSelected: (_) {
                    draft.missed = e.key;
                    onChanged();
                  },
                  materialTapTargetSize: MaterialTapTargetSize.padded,
                ),
            ],
          ),
        ],
        const SizedBox(height: Space.md),
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          dense: true,
          title: Text(l.mobile_crew_limits_quiet),
          subtitle: Text(l.mobile_crew_limits_quiet_hint),
          value: draft.quietOk,
          onChanged: (v) {
            draft.quietOk = v;
            onChanged();
          },
        ),
      ],
    );
  }
}
