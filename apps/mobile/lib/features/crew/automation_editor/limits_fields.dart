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
    Widget number(
      TextEditingController controller,
      String label, {
      String? hint,
    }) => Expanded(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          FieldLabel(label),
          const SizedBox(height: Space.sm),
          TextField(
            controller: controller,
            keyboardType: TextInputType.number,
            decoration: InputDecoration(
              hintText: hint ?? l.mobile_crew_limits_none,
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
        const SizedBox(height: Space.md),
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            number(
              draft.maxQueued,
              l.mobile_crew_limits_queued,
              hint: draft.defaultQueued == null
                  ? l.mobile_crew_limits_queued_default_none
                  : l.mobile_crew_limits_queued_default_one,
            ),
            const SizedBox(width: Space.md),
            // Keeps the field above the width of the two fields over it.
            const Spacer(),
          ],
        ),
        const SizedBox(height: Space.sm),
        Text(
          l.mobile_crew_limits_queued_hint,
          style: Theme.of(context).textTheme.bodySmall!
              .copyWith(color: c.faint),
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
                    style: Theme.of(context).textTheme.bodySmall!
                        .copyWith(color: c.text),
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
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          dense: true,
          title: Text(l.mobile_crew_limits_read_only),
          subtitle: Text(l.mobile_crew_limits_read_only_hint),
          value: draft.readOnly,
          onChanged: (v) {
            draft.readOnly = v;
            onChanged();
          },
        ),
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          dense: true,
          title: Text(l.mobile_crew_limits_may_ask),
          subtitle: Text(l.mobile_crew_limits_may_ask_hint),
          value: draft.actionsOn,
          onChanged: (v) {
            draft.actionsOn = v;
            onChanged();
          },
        ),
        if (draft.actionsOn) ...[
          const SizedBox(height: Space.sm),
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              number(
                draft.cardTimeout,
                l.mobile_crew_limits_card_timeout,
                hint: l.mobile_crew_limits_card_timeout_default,
              ),
              const SizedBox(width: Space.md),
              const Spacer(),
            ],
          ),
          const SizedBox(height: Space.sm),
          Text(
            l.mobile_crew_limits_card_timeout_hint,
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.faint),
          ),
        ],
      ],
    );
  }
}
