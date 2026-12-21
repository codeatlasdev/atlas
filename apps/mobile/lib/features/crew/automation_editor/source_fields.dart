/// The kinds that watch something: a GitHub repository, a path, another crewmate, a
/// service. Each edits [AutomationDraft] and calls `onChanged` to rebuild the sheet.
library;

import 'package:flutter/services.dart' show FilteringTextInputFormatter;
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/code_text.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/automation_editor/automation_draft.dart';
import 'package:atlas_mobile/features/crew/automation_editor/field_label.dart';

/// The GitHub events an automation can listen for: the hostd name and its label.
List<(String, String)> _githubEventOptions(AppLocalizations l) => [
  ('pr_opened', l.mobile_crew_automations_automations_pr_opened_label),
  (
    'pr_review_requested',
    l.mobile_crew_automations_source_fields_review_requested,
  ),
  ('issue_opened', l.mobile_crew_automations_source_fields_issue_opened),
  ('ci_failed', l.mobile_crew_automations_automations_ci_fails_label),
  ('ci_passed', l.mobile_crew_automations_automations_ci_passes_label),
  ('pr_synchronize', l.mobile_crew_automations_source_fields_pr_updated),
  ('release', l.mobile_crew_automations_source_fields_release_published),
  ('mention', l.mobile_crew_automations_source_fields_mentioned),
  ('issue_assigned', l.mobile_crew_automations_source_fields_issue_assigned),
  (
    'pr_review_comment',
    l.mobile_crew_automations_source_fields_review_comment_pr,
  ),
  ('issue_comment', l.mobile_crew_automations_source_fields_new_comment),
  ('workflow_run', l.mobile_crew_filters_event_workflow_run),
  ('deployment_status', l.mobile_crew_filters_event_deployment_status),
];

class GithubFields extends StatelessWidget {
  const GithubFields({super.key, required this.draft, required this.onChanged});

  final AutomationDraft draft;
  final VoidCallback onChanged;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        FieldLabel(
          context
              .l10n
              .mobile_crew_automations_source_fields_repository_owner_repo,
        ),
        const SizedBox(height: Space.sm),
        TextField(
          controller: draft.githubRepo,
          decoration: const InputDecoration(
            // i18n-ignore: protocol, path or URL text, not prose
            hintText: 'owner/repo',
            isDense: true,
          ),
          onChanged: (_) => onChanged(),
        ),
        const SizedBox(height: Space.md),
        FieldLabel(context.l10n.mobile_crew_automations_source_fields_events),
        const SizedBox(height: Space.sm),
        Wrap(
          spacing: 4,
          runSpacing: 4,
          children: [
            for (final (key, label) in _githubEventOptions(context.l10n))
              FilterChip(
                label: Text(
                  label,
                  style: Theme.of(context).textTheme.bodySmall!
                      .copyWith(color: c.text),
                ),
                selected: draft.githubEvents.contains(key),
                onSelected: (on) {
                  on
                      ? draft.githubEvents.add(key)
                      : draft.githubEvents.remove(key);
                  onChanged();
                },
                materialTapTargetSize: MaterialTapTargetSize.padded,
              ),
          ],
        ),
        if (draft.githubEvents.contains('ci_failed') ||
            draft.githubEvents.contains('ci_passed')) ...[
          const SizedBox(height: Space.sm),
          Text(
            context.l10n.mobile_crew_filters_ci_poll_hint,
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
        ],
        if (draft.githubEvents.contains('workflow_run')) ...[
          const SizedBox(height: Space.sm),
          CodeText(
            '${context.l10n.mobile_crew_filters_workflow_hint} '
            '${draft.hasRule('conclusion') ? context.l10n.mobile_crew_filters_workflow_replaced : context.l10n.mobile_crew_filters_workflow_default(codeLiteral(_success), codeLiteral(_failure))}',
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
        ],
        if (draft.githubEvents.contains('deployment_status')) ...[
          const SizedBox(height: Space.sm),
          CodeText(
            '${context.l10n.mobile_crew_filters_deployment_hint} '
            '${draft.hasRule('state') ? context.l10n.mobile_crew_filters_deployment_replaced : context.l10n.mobile_crew_filters_deployment_default(codeLiteral(_failure))}',
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
        ],
        if (draft.githubEvents.contains('issue_comment')) ...[
          const SizedBox(height: Space.md),
          FieldLabel(context.l10n.mobile_crew_filters_follow_days),
          const SizedBox(height: Space.sm),
          TextField(
            controller: draft.githubFollowDays,
            keyboardType: TextInputType.number,
            inputFormatters: [FilteringTextInputFormatter.digitsOnly],
            decoration: InputDecoration(
              hintText: '7',
              isDense: true,
              errorText: draft.followDaysValid
                  ? null
                  : context.l10n.mobile_crew_filters_follow_days_range,
            ),
            onChanged: (_) => onChanged(),
          ),
          const SizedBox(height: Space.sm),
          Text(
            context.l10n.mobile_crew_filters_follow_days_hint,
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
        ],
        const SizedBox(height: Space.md),
        FieldLabel(context.l10n.mobile_crew_filters_title),
        const SizedBox(height: Space.sm),
        for (final rule in draft.githubRules)
          _RuleRow(
            key: ObjectKey(rule),
            rule: rule,
            fields: draft.ruleFieldsFor(rule.field),
            onChanged: onChanged,
            onRemove: () {
              draft.githubRules.remove(rule);
              rule.value.dispose();
              onChanged();
            },
          ),
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton.icon(
            icon: const Icon(Icons.add, size: 18),
            label: Text(context.l10n.mobile_crew_filters_add),
            onPressed: () {
              draft.githubRules.add(draft.newRule());
              onChanged();
            },
          ),
        ),
        if (draft.githubRules.isNotEmpty)
          Text(
            context.l10n.mobile_crew_filters_hint,
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
      ],
    );
  }
}

/// One rule of a GitHub automation: field, operator, and the value (alternatives separated by commas).
class _RuleRow extends StatelessWidget {
  const _RuleRow({
    super.key,
    required this.rule,
    required this.fields,
    required this.onChanged,
    required this.onRemove,
  });

  final GithubRuleDraft rule;

  /// The fields the rule can be changed to (those of the events that are picked, and its own).
  final List<String> fields;
  final VoidCallback onChanged;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final ops = githubRuleFields[rule.field] ?? [rule.op];
    return Padding(
      padding: const EdgeInsets.only(bottom: Space.sm),
      child: Wrap(
        spacing: Space.sm,
        runSpacing: Space.sm,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          _RuleDropdown(
            value: rule.field,
            items: {for (final f in fields) f: _fieldLabel(l, f)},
            onChanged: (v) {
              if (v == null) return;
              rule.field = v;
              rule.op = githubRuleFields[v]!.first;
              if (v == 'draft') rule.value.text = 'false';
              onChanged();
            },
          ),
          _RuleDropdown(
            value: ops.contains(rule.op) ? rule.op : ops.first,
            items: {for (final o in ops) o: _opLabel(l, o)},
            onChanged: (v) {
              if (v == null) return;
              rule.op = v;
              onChanged();
            },
          ),
          SizedBox(
            width: 180,
            child: TextField(
              controller: rule.value,
              decoration: InputDecoration(
                hintText: _valueHint(l, rule.field),
                hintStyle: _valueHintIsLiteral(rule.field)
                    ? const TextStyle(
                        fontFamily: monoFamily,
                        fontFamilyFallback: monoFallback,
                      )
                    : null,
                isDense: true,
              ),
              onChanged: (_) => onChanged(),
            ),
          ),
          IconButton(
            tooltip: l.mobile_crew_filters_remove,
            icon: const Icon(Icons.close, size: 18),
            onPressed: onRemove,
          ),
        ],
      ),
    );
  }
}

/// A rule's field or operator picker. With large text the widest label is wider than the sheet, so the picker
/// then takes the sheet's width and shortens a label that still does not fit, instead of overflowing.
class _RuleDropdown extends StatelessWidget {
  const _RuleDropdown({
    required this.value,
    required this.items,
    required this.onChanged,
  });

  final String value;
  final Map<String, String> items;
  final ValueChanged<String?> onChanged;

  @override
  Widget build(BuildContext context) {
    final large = MediaQuery.textScalerOf(context).scale(14) > 14 * 1.3;
    final menu = DropdownButton<String>(
      value: value,
      isDense: true,
      isExpanded: large,
      items: [
        for (final e in items.entries)
          DropdownMenuItem(
            value: e.key,
            child: Text(e.value, overflow: TextOverflow.ellipsis),
          ),
      ],
      onChanged: onChanged,
    );
    if (!large) return menu;
    return LayoutBuilder(
      builder: (context, c) => SizedBox(width: c.maxWidth, child: menu),
    );
  }
}

String _fieldLabel(AppLocalizations l, String field) => switch (field) {
  'labels' => l.mobile_crew_filters_field_labels,
  'author' => l.mobile_crew_filters_field_author,
  'title' => l.mobile_crew_filters_field_title,
  'draft' => l.mobile_crew_filters_field_draft,
  'head_branch' => l.mobile_crew_filters_field_head_branch,
  'base_branch' => l.mobile_crew_filters_field_base_branch,
  'workflow' => l.mobile_crew_filters_field_workflow,
  'conclusion' => l.mobile_crew_filters_field_conclusion,
  'environment' => l.mobile_crew_filters_field_environment,
  'state' => l.mobile_crew_filters_field_state,
  _ => field,
};

// GitHub's own words: the values a person types into a rule. They are arguments of the messages, never prose.
const _success = 'success';
const _failure = 'failure';
const _cancelled = 'cancelled';
const _error = 'error';
const _production = 'production';
const _workflowFile = 'deploy.yml';

String _valueHint(AppLocalizations l, String field) => switch (field) {
  'workflow' => l.mobile_crew_filters_placeholder_workflow(_workflowFile),
  'conclusion' => l.mobile_crew_filters_placeholder_conclusion(
    _success,
    _failure,
    _cancelled,
  ),
  'environment' => l.mobile_crew_filters_placeholder_environment(_production),
  'state' => l.mobile_crew_filters_placeholder_state(
    _success,
    _failure,
    _error,
  ),
  _ => l.mobile_crew_filters_value_hint,
};

/// A value hint made only of GitHub's values reads in the mono face the value is typed in.
bool _valueHintIsLiteral(String field) =>
    field == 'conclusion' || field == 'environment' || field == 'state';

String _opLabel(AppLocalizations l, String op) => switch (op) {
  'any_of' => l.mobile_crew_filters_op_any_of,
  'none_of' => l.mobile_crew_filters_op_none_of,
  'is_one_of' => l.mobile_crew_filters_op_is_one_of,
  'contains' => l.mobile_crew_filters_op_contains,
  'starts_with' => l.mobile_crew_filters_op_starts_with,
  'is' => l.mobile_crew_filters_op_is,
  _ => op,
};

class FileFields extends StatelessWidget {
  const FileFields({super.key, required this.draft, required this.onChanged});

  final AutomationDraft draft;
  final VoidCallback onChanged;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      FieldLabel(context.l10n.mobile_crew_automations_source_fields_path),
      const SizedBox(height: Space.sm),
      TextField(
        controller: draft.filePath,
        // i18n-ignore: protocol, path or URL text, not prose
        decoration: const InputDecoration(hintText: '/src', isDense: true),
        onChanged: (_) => onChanged(),
      ),
      const SizedBox(height: Space.md),
      FieldLabel(
        context.l10n.mobile_crew_automations_source_fields_glob_optional,
      ),
      const SizedBox(height: Space.sm),
      TextField(
        controller: draft.fileGlob,
        // i18n-ignore: protocol, path or URL text, not prose
        decoration: const InputDecoration(hintText: '**/*.ts', isDense: true),
      ),
    ],
  );
}

class CrewmateFields extends StatelessWidget {
  const CrewmateFields({
    super.key,
    required this.draft,
    required this.onChanged,
  });

  final AutomationDraft draft;
  final VoidCallback onChanged;

  @override
  Widget build(BuildContext context) => _NameAndOutcome(
    label: context.l10n.mobile_crew_automations_source_fields_crewmate_name,
    hint: context.l10n.mobile_crew_automations_source_fields_reviewer,
    controller: draft.fromCrewmate,
    onChanged: onChanged,
    outcomes: [
      ButtonSegment(
        value: 'done',
        label: Text(
          context.l10n.mobile_crew_automations_source_fields_when_finishes,
        ),
      ),
      ButtonSegment(
        value: 'failed',
        label: Text(
          context.l10n.mobile_crew_automations_source_fields_when_fails,
        ),
      ),
    ],
    outcome: draft.crewmateOn,
    onOutcome: (v) => draft.crewmateOn = v,
  );
}

class ServiceFields extends StatelessWidget {
  const ServiceFields({
    super.key,
    required this.draft,
    required this.onChanged,
  });

  final AutomationDraft draft;
  final VoidCallback onChanged;

  @override
  Widget build(BuildContext context) => _NameAndOutcome(
    label: context.l10n.mobile_crew_automations_source_fields_service_name,
    // i18n-ignore: protocol, path or URL text, not prose
    hint: 'api',
    controller: draft.service,
    onChanged: onChanged,
    outcomes: [
      ButtonSegment(
        value: 'failed',
        label: Text(
          context.l10n.mobile_crew_automations_source_fields_when_fails,
        ),
      ),
      ButtonSegment(
        value: 'recovered',
        label: Text(
          context.l10n.mobile_crew_automations_source_fields_when_recovers,
        ),
      ),
    ],
    outcome: draft.serviceOn,
    onOutcome: (v) => draft.serviceOn = v,
  );
}

/// What a crewmate or a service trigger asks: a name, and which outcome of it to react to.
class _NameAndOutcome extends StatelessWidget {
  const _NameAndOutcome({
    required this.label,
    required this.hint,
    required this.controller,
    required this.onChanged,
    required this.outcomes,
    required this.outcome,
    required this.onOutcome,
  });

  final String label;
  final String hint;
  final TextEditingController controller;
  final VoidCallback onChanged;
  final List<ButtonSegment<String>> outcomes;
  final String outcome;
  final void Function(String outcome) onOutcome;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      FieldLabel(label),
      const SizedBox(height: Space.sm),
      TextField(
        controller: controller,
        decoration: InputDecoration(hintText: hint, isDense: true),
        onChanged: (_) => onChanged(),
      ),
      const SizedBox(height: Space.md),
      SegmentedButton<String>(
        segments: outcomes,
        selected: {outcome},
        onSelectionChanged: (s) {
          onOutcome(s.first);
          onChanged();
        },
        showSelectedIcon: false,
      ),
    ],
  );
}
