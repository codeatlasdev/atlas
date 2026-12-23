import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:intl/intl.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/route_page.dart';
import 'package:atlas_mobile/features/crew/profile/crewmate_profile_screen.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';

/// Under a task, what the crew server knows beyond its reply: the card of a tool that keeps being refused, why the task
/// did not finish and where it stopped, and whether the message about it reached you (#1221, #1229, #1233).
class TaskNotes extends ConsumerWidget {
  const TaskNotes({
    super.key,
    required this.task,
    required this.device,
    required this.crewmateId,
    required this.crewmateName,
    this.onCall,
  });

  final CrewmateTask task;
  final MacDevice device;
  final String crewmateId;
  final String crewmateName;

  /// Stands in for the connection in a test.
  final void Function(String command, Map<String, dynamic> args)? onCall;

  Future<void> _call(
    BuildContext context,
    WidgetRef ref,
    String command, [
    Map<String, dynamic> extra = const {},
  ]) async {
    final args = {'id': crewmateId, 'task': task.id, ...extra};
    if (onCall != null) return onCall!(command, args);
    final messenger = ScaffoldMessenger.of(context);
    try {
      final mux = await requireMuxOf(ref, device);
      await mux.call(command, args);
    } on DeviceUnavailable catch (e) {
      messenger.showSnackBar(SnackBar(content: Text(e.message)));
    }
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final small = Theme.of(context).textTheme.bodySmall!
        .copyWith(color: c.muted, height: 1.4);
    final live = !const {'done', 'failed', 'cancelled'}.contains(task.state);
    final ended = task.endedBecause;
    final cause = ended == null ? null : causeText(l, ended);
    final step = ended?.stoppedAt;
    // This phone's owner; a member's lines are in the desktop's task view.
    final lines = [
      for (final d in task.deliveries)
        if (d.who == 'owner') ?deliveryText(l, d),
    ].join(' · ');
    final lost = task.deliveries.any(
      (d) => d.state == 'failed' || d.state == 'held',
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (live)
          for (final n in task.needs)
            Container(
              key: ValueKey('need-${n.kind}-${n.what}'),
              margin: const EdgeInsets.only(top: Space.xs, right: 48),
              padding: const EdgeInsets.all(Space.md),
              decoration: BoxDecoration(
                color: c.raised,
                borderRadius: BorderRadius.circular(16),
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    needText(l, n, crewmateName),
                    style: Theme.of(context).textTheme.bodyMedium,
                  ),
                  // The phone has the crewmate's tools and secrets; a sign-in and a policy rule are the desktop's.
                  if (n.kind != 'grant' && n.kind != 'secret')
                    Text(l.mobile_crew_run_fix_on_desktop, style: small),
                  const SizedBox(height: Space.sm),
                  Wrap(
                    spacing: Space.sm,
                    children: [
                      if (n.kind == 'grant' || n.kind == 'secret')
                        TextButton(
                          onPressed: () => pushScreen<void>(
                            context,
                            CrewmateProfileScreen(
                              device: device,
                              crewmateId: crewmateId,
                            ),
                          ),
                          child: Text(l.mobile_crew_run_need_open),
                        ),
                      TextButton(
                        onPressed: () =>
                            _call(context, ref, 'crew_task_unblock'),
                        child: Text(l.mobile_crew_run_need_retry),
                      ),
                      TextButton(
                        onPressed: () => _call(
                          context,
                          ref,
                          'crew_task_unblock',
                          {'skip': true},
                        ),
                        child: Text(l.mobile_crew_run_need_skip),
                      ),
                    ],
                  ),
                ],
              ),
            ),
        if (cause != null)
          Padding(
            padding: const EdgeInsets.only(top: Space.xs),
            child: Text(cause, style: small),
          ),
        // The phone edits no budget and no policy rule.
        if (const {
          'wall_time',
          'budget',
          'policy_refused',
        }.contains(ended?.cause))
          Text(l.mobile_crew_run_fix_on_desktop, style: small),
        if (ended != null && step != null)
          Text(
            ended.item != null && ended.of != null
                ? l.mobile_crew_run_stopped_at_item(
                    step,
                    ended.item!,
                    ended.of!,
                  )
                : l.mobile_crew_run_stopped_at(step),
            style: small.copyWith(fontStyle: FontStyle.italic),
          ),
        if (task.outcome == 'quiet' && lines.isEmpty)
          Padding(
            padding: const EdgeInsets.only(top: Space.xs),
            child: Text(l.mobile_crew_run_quiet_nobody_told, style: small),
          ),
        if (lines.isNotEmpty)
          Padding(
            padding: const EdgeInsets.only(top: Space.xs),
            child: Text(lines, style: small),
          ),
        if (lines.isNotEmpty && lost)
          TextButton(
            onPressed: () => _call(context, ref, 'crewmate_notify_again'),
            child: Text(l.mobile_crew_run_delivery_again),
          ),
      ],
    );
  }
}

/// "Telegram: sent 09:02"; null for a state a newer crew server added.
String? deliveryText(AppLocalizations l, TaskDelivery d) {
  // i18n-ignore: product names, the same in every language
  final channel = d.channel == 'telegram' ? 'Telegram' : 'Push';
  final why = switch (d.reason) {
    'blocked' => l.mobile_crew_run_why_blocked,
    'rate_limited' => l.mobile_crew_run_why_rate_limited,
    'rejected' => l.mobile_crew_run_why_rejected,
    'server' => l.mobile_crew_run_why_server,
    'network' => l.mobile_crew_run_why_network,
    'no_chat' => l.mobile_crew_run_why_no_chat,
    'no_phone' => l.mobile_crew_run_why_no_phone,
    'connected' => l.mobile_crew_run_why_connected,
    'recent' => l.mobile_crew_run_why_recent,
    'off' => l.mobile_crew_run_why_off,
    'expired' => l.mobile_crew_run_why_expired,
    _ => l.mobile_crew_run_why_unknown,
  };
  String clock(int s) =>
      DateFormat.Hm(l.localeName)
          .format(DateTime.fromMillisecondsSinceEpoch(s * 1000));
  return switch (d.state) {
    'sent' => l.mobile_crew_run_delivery_sent(channel, clock(d.at)),
    'held' when d.until != null => l.mobile_crew_run_delivery_held_until(
      channel,
      clock(d.until!),
    ),
    'held' => l.mobile_crew_run_delivery_held(channel),
    'skipped' => l.mobile_crew_run_delivery_skipped(channel, why),
    'failed' => l.mobile_crew_run_delivery_failed(channel, why),
    _ => null,
  };
}

/// The sentence of a cause; null for `unknown` and classes a newer crew server added.
String? causeText(AppLocalizations l, TaskEnded e) {
  final detail = e.detail ?? '';
  return switch (e.cause) {
    'engine_limit' => l.mobile_crew_run_ended_engine_limit,
    'budget' => l.mobile_crew_run_ended_budget,
    'wall_time' when detail.isEmpty => l.mobile_crew_run_ended_wall_time,
    'wall_time' => l.mobile_crew_run_ended_wall_time_minutes(detail),
    'approval_expired' => l.mobile_crew_run_ended_approval_expired(detail),
    'approval_denied' => l.mobile_crew_run_ended_approval_denied,
    'policy_refused' => l.mobile_crew_run_ended_policy_refused(detail),
    'oom_or_cgroup' => l.mobile_crew_run_ended_oom,
    'engine_error' => l.mobile_crew_run_ended_engine_error,
    'paused' => l.mobile_crew_run_ended_paused,
    'server_restart' => l.mobile_crew_run_ended_server_restart,
    _ => null,
  };
}

String needText(AppLocalizations l, TaskNeed n, String name) {
  final what = n.label ?? n.what;
  return switch (n.kind) {
    'grant' => l.mobile_crew_run_need_grant(name, what, n.tool),
    'sign_in' => l.mobile_crew_run_need_sign_in(name, what, n.tool),
    'secret' => l.mobile_crew_run_need_secret(name, what, n.tool),
    _ => l.mobile_crew_run_need_rule(name, what, n.tool),
  };
}
