import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/automation_editor/automation_draft.dart';
import 'package:atlas_mobile/features/crew/automation_editor/field_label.dart';
import 'package:atlas_mobile/features/crew/automations.dart';

/// The trigger kind of the automation: a chip per kind the phone can change. A kind it cannot change shows its name
/// instead, so it never turns into another.
class KindPicker extends StatelessWidget {
  const KindPicker({super.key, required this.draft, required this.onChanged});

  final AutomationDraft draft;
  final VoidCallback onChanged;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      FieldLabel(
        context.l10n.mobile_crew_automations_automation_editor_sheet_trigger,
      ),
      const SizedBox(height: Space.sm),
      if (draft.kind == AutomationKind.other) ...[
        Text(
          describeTrigger(
            context.l10n,
            draft.existing!.kind,
            unknown: context.l10n.mobile_crew_unknown_update,
          ),
          style: Theme.of(context).textTheme.bodyLarge,
        ),
        const SizedBox(height: Space.xs),
        Text(
          context
              .l10n
              .mobile_crew_automations_automation_editor_sheet_rest_on_computer,
          style: Theme.of(context).textTheme.bodySmall!
              .copyWith(color: AtlasColors.of(context).muted),
        ),
      ] else
        Wrap(
          spacing: 6,
          runSpacing: 6,
          children: [
            for (final k in AutomationKind.values)
              if (k != AutomationKind.other)
                ChoiceChip(
                  label: Text(
                    k.labelIn(context.l10n),
                    style: Theme.of(context).textTheme.bodySmall!
                        .copyWith(color: AtlasColors.of(context).text),
                  ),
                  selected: draft.kind == k,
                  onSelected: (_) {
                    draft.kind = k;
                    onChanged();
                  },
                  materialTapTargetSize: MaterialTapTargetSize.padded,
                ),
          ],
        ),
    ],
  );
}
