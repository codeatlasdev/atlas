/// The profile's Automations section: one swipe-to-delete row per trigger and an Add button.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/automations.dart';
import 'package:atlas_mobile/features/crew/profile/profile_rows.dart';

class AutomationsSection extends StatelessWidget {
  const AutomationsSection({
    super.key,
    required this.crewmate,
    required this.now,
    required this.onAdd,
    required this.onEdit,
    required this.onDelete,
    required this.onToggle,
  });

  final CrewmateEntry crewmate;
  final DateTime now;
  final VoidCallback onAdd;
  final void Function(Trigger) onEdit;
  final void Function(Trigger) onDelete;
  final void Function(Trigger, bool) onToggle;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return ProfileSection(
      title: context.l10n.mobile_crew_profile_automations_section_automations,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (crewmate.triggers.isEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: Space.md),
              child: Text(
                context.l10n
                    .mobile_crew_profile_automations_section_just_ask_every_weekday(
                      crewmate.name,
                    ),
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(color: c.muted, height: 1.4),
              ),
            )
          else
            for (final t in crewmate.triggers)
              TriggerRow(
                trigger: t,
                now: now,
                onEdit: () => onEdit(t),
                onDelete: () => onDelete(t),
                onToggle: (v) => onToggle(t, v),
              ),
          const SizedBox(height: Space.sm),
          OutlinedButton.icon(
            onPressed: onAdd,
            icon: const Icon(Icons.add, size: 16),
            label: Text(
              context
                  .l10n
                  .mobile_crew_automations_automation_editor_sheet_add_automation,
            ),
          ),
        ],
      ),
    );
  }
}

class TriggerRow extends StatelessWidget {
  const TriggerRow({
    super.key,
    required this.trigger,
    required this.now,
    required this.onEdit,
    required this.onDelete,
    required this.onToggle,
  });

  final Trigger trigger;
  final DateTime now;
  final VoidCallback onEdit;
  final VoidCallback onDelete;
  final void Function(bool) onToggle;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    // A kind this build does not know has no editor: it is described, toggled and deleted, never edited.
    final editable = trigger.kind is! UnknownTrigger;
    final desc = describeTrigger(
      context.l10n,
      trigger.kind,
      tz: trigger.tz,
      unknown: context.l10n.mobile_crew_unknown_update,
    );
    final nextStr = trigger.nextFire != null
        ? describeNext(context.l10n, trigger.nextFire!, now)
        : null;

    return Dismissible(
      key: ValueKey(trigger.id),
      direction: DismissDirection.endToStart,
      background: Container(
        alignment: Alignment.centerRight,
        padding: const EdgeInsets.only(right: Space.lg),
        color: c.error.withValues(alpha: .15),
        child: Icon(Icons.delete_outline, color: c.error, size: 20),
      ),
      confirmDismiss: (_) async {
        onDelete();
        return false; // actual removal is handled via _saveTriggers
      },
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: Space.xs),
        child: Row(
          children: [
            Expanded(
              child: InkWell(
                onTap: editable ? onEdit : null,
                borderRadius: BorderRadius.circular(Space.radiusSm),
                child: Padding(
                  padding: const EdgeInsets.symmetric(vertical: Space.xs),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        desc,
                        style: Theme.of(context).textTheme.bodyLarge!
                            .copyWith(color: c.text),
                      ),
                      if (trigger.invalid != null) ...[
                        const SizedBox(height: 2),
                        Text(
                          context.l10n
                              .mobile_crew_ops_routines_section_not_running(
                                trigger.invalid!,
                              ),
                          key: Key('automation-invalid-${trigger.id}'),
                          style: Theme.of(context).textTheme.bodySmall!
                              .copyWith(color: c.error),
                        ),
                      ] else if (nextStr != null) ...[
                        const SizedBox(height: 2),
                        Text(
                          context.l10n
                              .mobile_crew_profile_automations_section_next(
                                nextStr,
                              ),
                          style: Theme.of(context).textTheme.bodySmall!
                              .copyWith(color: c.muted),
                        ),
                      ],
                    ],
                  ),
                ),
              ),
            ),
            Switch(
              value: trigger.enabled,
              onChanged: onToggle,
              activeThumbColor: c.accent,
            ),
            if (editable)
              IconButton(
                icon: Icon(Icons.edit_outlined, size: 16, color: c.faint),
                onPressed: onEdit,
                tooltip: context.l10n.common_action_edit,
              ),
          ],
        ),
      ),
    );
  }
}
