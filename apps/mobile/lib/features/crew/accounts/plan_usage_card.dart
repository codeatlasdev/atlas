/// Plan usage (#1267) in Crew settings: each engine account's 5-hour and weekly windows with the time they start over. An
/// account nobody can read says "Not available" and why; an old reading says its age.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';

String planWindowName(AppLocalizations l, PlanWindow w) {
  final name = switch (w.name) {
    '5h' => l.mobile_crew_accounts_plan_window_5h,
    'week' => l.mobile_crew_accounts_plan_window_week,
    'month' => l.mobile_crew_accounts_plan_window_month,
    _ => w.name,
  };
  return w.provider == null ? name : '${w.provider} · $name';
}

String? planReasonText(AppLocalizations l, String? reason) => switch (reason) {
  'not_installed' => l.mobile_crew_accounts_state_not_installed,
  'signed_out' => l.mobile_crew_accounts_state_needs_signin,
  'no_plan' => l.mobile_crew_accounts_plan_reason_no_plan,
  'unsupported' => l.mobile_crew_accounts_plan_reason_unsupported,
  'unreadable' => l.mobile_crew_accounts_plan_reason_unreadable,
  'failed' => l.mobile_crew_accounts_plan_reason_failed,
  _ => null,
};

String _when(String locale, int seconds) =>
    DateFormat.MMMd(locale)
        .add_jm()
        .format(DateTime.fromMillisecondsSinceEpoch(seconds * 1000));

class PlanUsageCard extends ConsumerWidget {
  const PlanUsageCard({super.key, required this.device});
  final MacDevice device;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    // A server older than the command, or one still loading, shows nothing.
    final rows = ref.watch(planUsageProvider(device)).value ?? const [];
    if (rows.isEmpty) return const SizedBox.shrink();
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final text = Theme.of(context).textTheme;
    final locale = Localizations.localeOf(context).toString();
    final muted = text.bodySmall!.copyWith(color: c.muted);
    return AtlasCard(
      key: const Key('plan-usage'),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            l.mobile_crew_accounts_plan_title,
            style: text.bodyLarge!.copyWith(fontWeight: FontWeight.w600),
          ),
          for (final r in rows)
            Padding(
              key: Key('plan-${r.engine}-${r.account}'),
              padding: const EdgeInsets.only(top: Space.sm),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    r.label.isEmpty
                        ? r.engineName
                        : '${r.engineName} · ${r.label}',
                    style: text.bodyLarge!,
                  ),
                  if (r.windows.isEmpty)
                    Text(
                      [
                        l.mobile_crew_accounts_plan_not_available,
                        ?planReasonText(l, r.reason),
                      ].join(': '),
                      style: muted,
                    ),
                  for (final w in r.windows) ...[
                    const SizedBox(height: Space.xs),
                    Text(
                      l.mobile_crew_accounts_plan_line(
                        planWindowName(l, w),
                        w.usedPct,
                      ),
                      style: text.bodyMedium!,
                    ),
                    ClipRRect(
                      borderRadius: BorderRadius.circular(3),
                      child: LinearProgressIndicator(
                        value: (w.usedPct / 100).clamp(0, 1),
                        minHeight: 6,
                        color: w.usedPct >= planHighPct ? c.warning : c.accent,
                        backgroundColor: c.borderSubtle,
                        semanticsLabel: planWindowName(l, w),
                      ),
                    ),
                    if (w.resetsAt != null)
                      Text(
                        l.mobile_crew_accounts_plan_resets(
                          _when(locale, w.resetsAt!),
                        ),
                        style: muted,
                      ),
                  ],
                  if (r.state == 'stale' && r.readAt != null)
                    Text(
                      [
                        l.mobile_crew_accounts_plan_stale(
                          _when(locale, r.readAt!),
                        ),
                        ?planReasonText(l, r.reason),
                      ].join('. '),
                      style: muted,
                    ),
                ],
              ),
            ),
        ],
      ),
    );
  }
}
