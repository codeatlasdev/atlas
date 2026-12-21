/// The kinds that watch something: a GitHub repository, a path, another crewmate, a
/// service. Each edits [AutomationDraft] and calls `onChanged` to rebuild the sheet.
library;

import 'package:flutter/services.dart' show FilteringTextInputFormatter;
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/automation_editor/automation_draft.dart';
import 'package:atlas_mobile/features/crew/automation_editor/field_label.dart';

const _githubEventOptions = [
  ('pr_opened', 'PR opened'),
  ('pr_review_requested', 'Review requested'),
  ('issue_opened', 'Issue opened'),
  ('ci_failed', 'CI fails'),
  ('ci_passed', 'CI passes'),
  ('pr_synchronize', 'PR updated'),
  ('release', 'Release published'),
  ('mention', 'You are mentioned'),
  ('issue_assigned', 'Issue assigned to you'),
  ('pr_review_comment', 'Review comment on a PR'),
  ('issue_comment', 'New comment'),
  ('workflow_run', 'Workflow finished'),
  ('deployment_status', 'Deploy finished'),
];

/// The words of the two events of #1326, from the catalog (the older ones above are English only).
String _eventLabel(AppLocalizations l, String key, String english) =>
    switch (key) {
      'workflow_run' => l.mobile_crew_filters_event_workflow_run,
      'deployment_status' => l.mobile_crew_filters_event_deployment_status,
      _ => english,
    };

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
        const FieldLabel('Repository (owner/repo)'),
        const SizedBox(height: Space.sm),
        TextField(
          controller: draft.githubRepo,
          decoration: const InputDecoration(
            hintText: 'owner/repo',
            isDense: true,
          ),
          onChanged: (_) => onChanged(),
        ),
        const SizedBox(height: Space.md),
        const FieldLabel('Events'),
        const SizedBox(height: Space.sm),
        Wrap(
          spacing: 4,
          runSpacing: 4,
          children: [
            for (final (key, label) in _githubEventOptions)
              FilterChip(
                label: Text(
                  _eventLabel(context.l10n, key, label),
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
          Text(
            '${context.l10n.mobile_crew_filters_workflow_hint} '
            '${draft.hasRule('conclusion') ? context.l10n.mobile_crew_filters_workflow_replaced : context.l10n.mobile_crew_filters_workflow_default}',
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
        ],
        if (draft.githubEvents.contains('deployment_status')) ...[
          const SizedBox(height: Space.sm),
          Text(
            '${context.l10n.mobile_crew_filters_deployment_hint} '
            '${draft.hasRule('state') ? context.l10n.mobile_crew_filters_deployment_replaced : context.l10n.mobile_crew_filters_deployment_default}',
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

String _valueHint(AppLocalizations l, String field) => switch (field) {
  'workflow' => l.mobile_crew_filters_placeholder_workflow,
  'conclusion' => l.mobile_crew_filters_placeholder_conclusion,
  'environment' => l.mobile_crew_filters_placeholder_environment,
  'state' => l.mobile_crew_filters_placeholder_state,
  _ => l.mobile_crew_filters_value_hint,
};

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
      const FieldLabel('Path'),
      const SizedBox(height: Space.sm),
      TextField(
        controller: draft.filePath,
        decoration: const InputDecoration(hintText: '/src', isDense: true),
        onChanged: (_) => onChanged(),
      ),
      const SizedBox(height: Space.md),
      const FieldLabel('Glob (optional)'),
      const SizedBox(height: Space.sm),
      TextField(
        controller: draft.fileGlob,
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
    label: 'Crewmate name',
    hint: 'Reviewer',
    controller: draft.fromCrewmate,
    onChanged: onChanged,
    outcomes: const [
      ButtonSegment(value: 'done', label: Text('When it finishes')),
      ButtonSegment(value: 'failed', label: Text('When it fails')),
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
    label: 'Service name',
    hint: 'api',
    controller: draft.service,
    onChanged: onChanged,
    outcomes: const [
      ButtonSegment(value: 'failed', label: Text('When it fails')),
      ButtonSegment(value: 'recovered', label: Text('When it recovers')),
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
