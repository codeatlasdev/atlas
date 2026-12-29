/// Bottom-sheet editor for creating or editing a crewmate automation trigger.
/// Returns a [Trigger] when the user taps Save, or null when cancelled.
///
/// The fields live in an [AutomationDraft]; `automation_editor/` holds the form of each
/// trigger kind.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/automation_editor/automation_draft.dart';
import 'package:atlas_mobile/features/crew/automation_editor/field_label.dart';
import 'package:atlas_mobile/features/crew/automation_editor/interval_fields.dart';
import 'package:atlas_mobile/features/crew/automation_editor/limits_fields.dart';
import 'package:atlas_mobile/features/crew/automation_editor/schedule_fields.dart';
import 'package:atlas_mobile/features/crew/automation_editor/session_field.dart';
import 'package:atlas_mobile/features/crew/automation_editor/source_fields.dart';
import 'package:atlas_mobile/features/crew/automations.dart';

/// Show the automation editor sheet and return the resulting [Trigger], or null
/// if the user cancelled.  Pass [existing] to edit an existing trigger.
Future<Trigger?> showAutomationEditor(
  BuildContext context, {
  Trigger? existing,
  required String crewmateName,
  bool limits = false,
  bool session = false,
  bool sessionSubject = false,
}) {
  return showModalBottomSheet<Trigger>(
    context: context,
    isScrollControlled: true,
    useSafeArea: true,
    builder: (_) => _AutomationEditorSheet(
      existing: existing,
      crewmateName: crewmateName,
      limits: limits,
      session: session,
      sessionSubject: sessionSubject,
    ),
  );
}

class _AutomationEditorSheet extends StatefulWidget {
  const _AutomationEditorSheet({
    this.existing,
    required this.crewmateName,
    required this.limits,
    required this.session,
    required this.sessionSubject,
  });
  final Trigger? existing;
  final bool limits;

  /// The server has `crew_session` and the crewmate's engine keeps a conversation: the choice shows and is sent.
  final bool session;

  /// The server also has `crew_session_subject`: a GitHub automation can choose one conversation per issue.
  final bool sessionSubject;
  final String crewmateName;

  @override
  State<_AutomationEditorSheet> createState() => _AutomationEditorSheetState();
}

class _AutomationEditorSheetState extends State<_AutomationEditorSheet> {
  late final _draft = AutomationDraft(widget.existing)
    ..sessionEnabled = widget.session;

  @override
  void dispose() {
    _draft.dispose();
    super.dispose();
  }

  void _refresh() => setState(() {});

  void _save() {
    if (!_draft.valid) return;
    Navigator.of(context).pop(_draft.toTrigger());
  }

  @override
  Widget build(BuildContext context) {
    final isNew = widget.existing == null;

    return Padding(
      padding: EdgeInsets.fromLTRB(
        Space.lg,
        0,
        Space.lg,
        Space.lg + MediaQuery.viewInsetsOf(context).bottom,
      ),
      child: SingleChildScrollView(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            // Header
            Padding(
              padding: const EdgeInsets.symmetric(vertical: Space.md),
              child: Row(
                children: [
                  Expanded(
                    child: Text(
                      isNew
                          ? context
                                .l10n
                                .mobile_crew_automations_automation_editor_sheet_new_automation
                          : context
                                .l10n
                                .mobile_crew_automations_automation_editor_sheet_edit_automation,
                      style: Theme.of(context).textTheme.titleMedium,
                    ),
                  ),
                  TextButton(
                    onPressed: () => Navigator.of(context).pop(),
                    child: Text(context.l10n.common_action_cancel),
                  ),
                ],
              ),
            ),

            // Kind picker: a kind the phone cannot change shows its name instead, so it never turns into another.
            FieldLabel(
              context
                  .l10n
                  .mobile_crew_automations_automation_editor_sheet_trigger,
            ),
            const SizedBox(height: Space.sm),
            if (_draft.kind == AutomationKind.other) ...[
              Text(
                describeTrigger(
                  context.l10n,
                  widget.existing!.kind,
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
                        selected: _draft.kind == k,
                        onSelected: (_) {
                          _draft.kind = k;
                          _refresh();
                        },
                        materialTapTargetSize: MaterialTapTargetSize.padded,
                      ),
                ],
              ),
            const SizedBox(height: Space.lg),

            // Kind-specific fields
            switch (_draft.kind) {
              AutomationKind.schedule => ScheduleFields(
                draft: _draft,
                onChanged: _refresh,
              ),
              AutomationKind.interval => IntervalFields(
                draft: _draft,
                onChanged: _refresh,
              ),
              AutomationKind.github => GithubFields(
                draft: _draft,
                onChanged: _refresh,
              ),
              AutomationKind.file => FileFields(
                draft: _draft,
                onChanged: _refresh,
              ),
              AutomationKind.crewmate => CrewmateFields(
                draft: _draft,
                onChanged: _refresh,
              ),
              AutomationKind.service => ServiceFields(
                draft: _draft,
                onChanged: _refresh,
              ),
              AutomationKind.other => const SizedBox.shrink(),
            },

            const SizedBox(height: Space.lg),

            // Limits, on a crew server that has them
            if (widget.session) ...[
              SessionField(
                draft: _draft,
                onChanged: _refresh,
                subject: widget.sessionSubject,
              ),
              const SizedBox(height: Space.lg),
            ],
            if (widget.limits) ...[
              LimitsFields(draft: _draft, onChanged: _refresh),
              const SizedBox(height: Space.lg),
            ],

            // Prompt
            FieldLabel(
              context
                  .l10n
                  .mobile_crew_automations_automation_editor_sheet_prompt,
            ),
            const SizedBox(height: Space.sm),
            TextField(
              controller: _draft.prompt,
              minLines: 2,
              maxLines: 5,
              decoration: InputDecoration(
                hintText: context.l10n
                    .mobile_crew_automations_automation_editor_sheet_what_should_do_when(
                      widget.crewmateName,
                    ),
                isDense: true,
              ),
              onChanged: (_) => _refresh(),
            ),
            const SizedBox(height: Space.xl),

            // Save
            SizedBox(
              width: double.infinity,
              child: FilledButton(
                onPressed: _draft.valid ? _save : null,
                child: Text(
                  isNew
                      ? context
                            .l10n
                            .mobile_crew_automations_automation_editor_sheet_add_automation
                      : context.l10n.common_action_save,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
