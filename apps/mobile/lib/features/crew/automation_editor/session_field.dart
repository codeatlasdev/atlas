import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/automation_editor/automation_draft.dart';
import 'package:atlas_mobile/features/crew/automation_editor/field_label.dart';

/// Whether the tasks of an automation start a conversation of their own, resume the one of its last task, or do what the
/// crewmate does (#1063). On a server that has it, a GitHub automation can also keep one conversation per issue or pull
/// request (#1323).
class SessionField extends StatelessWidget {
  const SessionField({
    super.key,
    required this.draft,
    required this.onChanged,
    this.subject = false,
  });

  final AutomationDraft draft;
  final VoidCallback onChanged;

  /// The server has `crew_session_subject`.
  final bool subject;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final choices = <String?, String>{
      null: l.mobile_crew_limits_session_inherit,
      'fresh': l.mobile_crew_limits_session_fresh,
      'continue': l.mobile_crew_limits_session_continue,
      // Only a GitHub event is about an issue or pull request: no other automation has a subject (hostd refuses it).
      if (subject &&
          (draft.kind == AutomationKind.github ||
              draft.session == 'per_subject'))
        'per_subject': l.mobile_crew_limits_session_per_subject,
    };
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        FieldLabel(l.mobile_crew_limits_session),
        const SizedBox(height: Space.sm),
        Wrap(
          spacing: 6,
          runSpacing: 6,
          children: [
            for (final e in choices.entries)
              ChoiceChip(
                label: Text(
                  e.value,
                  style: Theme.of(context).textTheme.bodySmall!
                      .copyWith(color: c.text),
                ),
                selected: draft.session == e.key,
                onSelected: (_) {
                  draft.session = e.key;
                  onChanged();
                },
                materialTapTargetSize: MaterialTapTargetSize.padded,
              ),
          ],
        ),
        const SizedBox(height: Space.sm),
        Text(
          // i18n-ignore: protocol, path or URL text, not prose
          draft.session == 'per_subject'
              ? l.mobile_crew_limits_session_subject_hint
              : l.mobile_crew_limits_session_hint,
          style: Theme.of(context).textTheme.bodySmall!
              .copyWith(color: c.faint),
        ),
      ],
    );
  }
}
