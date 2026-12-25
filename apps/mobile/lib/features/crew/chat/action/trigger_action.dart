import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/widgets/pill_buttons.dart';

/// `add_trigger`: the crewmate proposes an automation; the user adds it or skips.
class AddTriggerAction extends StatelessWidget {
  const AddTriggerAction({
    super.key,
    required this.action,
    required this.crewmateId,
    required this.busy,
    required this.onAdd,
    required this.onSkip,
  });

  final TaskAction action;
  final String crewmateId;
  final bool busy;
  final VoidCallback onAdd;
  final VoidCallback onSkip;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final triggerKind = action.triggerKind;
    final triggerPrompt = action.triggerPrompt;
    final resolved = action.reason;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            Icon(Icons.schedule_outlined, size: 14, color: c.warning),
            const SizedBox(width: Space.sm),
            Flexible(
              child: Text(
                context.l10n
                    .mobile_crew_chat_trigger_action_wants_add_automation(
                      action.name ?? crewmateId,
                    ),
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(fontWeight: FontWeight.w600, color: c.warning),
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ],
        ),
        const SizedBox(height: Space.sm),
        if (triggerKind != null) ...[
          Text(
            _describeTriggerKind(context, triggerKind),
            style: Theme.of(context).textTheme.bodyMedium!
                .copyWith(color: c.text),
          ),
          const SizedBox(height: 2),
        ],
        if (triggerPrompt != null && triggerPrompt.isNotEmpty) ...[
          Text(
            triggerPrompt,
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
          ),
          const SizedBox(height: 2),
        ],
        if (resolved != null) ...[
          Text(
            resolved,
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
          const SizedBox(height: Space.sm),
        ] else
          const SizedBox(height: Space.sm),
        Row(
          children: [
            WarnPillButton(
              label: context.l10n.common_action_add,
              onPressed: busy ? null : onAdd,
            ),
            const SizedBox(width: Space.sm),
            OutlinePillButton(
              label: context.l10n.mobile_crew_chat_action_not_now,
              onPressed: busy ? null : onSkip,
            ),
          ],
        ),
      ],
    );
  }
}

String _describeTriggerKind(BuildContext context, TriggerKind kind) =>
    switch (kind) {
      ScheduleTrigger(:final cron) =>
        context.l10n.mobile_crew_chat_trigger_schedule(cron),
      IntervalTrigger(:final everySecs) =>
        context.l10n.mobile_crew_chat_trigger_every(_formatInterval(everySecs)),
      WebhookTrigger() => context.l10n.mobile_crew_chat_trigger_webhook,
      GithubTrigger(:final repo, :final events) =>
        switch (kind.extra['pr']) {
          final int n => context.l10n.mobile_crew_prs_watching(n, repo),
          _ => context.l10n.mobile_crew_chat_trigger_github(
            repo,
            events.join(', '),
          ),
        },
      FileTrigger(:final path, :final glob) =>
        context.l10n.mobile_crew_chat_trigger_file(
          '$path${glob != null ? '/$glob' : ''}',
        ),
      CrewmateTrigger(:final fromCrewmate, :final on) =>
        context.l10n.mobile_crew_chat_trigger_crewmate(fromCrewmate, on),
      ServiceTrigger(:final service, :final on) =>
        context.l10n.mobile_crew_chat_trigger_service(service, on),
      UnknownTrigger() => context.l10n.mobile_crew_unknown_update,
    };

String _formatInterval(int secs) {
  if (secs < 60) return '${secs}s';
  if (secs < 3600) return '${secs ~/ 60}m';
  return '${secs ~/ 3600}h';
}
