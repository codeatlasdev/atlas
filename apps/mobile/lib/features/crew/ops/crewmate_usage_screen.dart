/// A crewmate's token usage (today, 7 days, 30 days, a 30-day bar chart, the cost the engine reported) and
/// what the engine CLIs expose about their limits. The desktop's Usage section, plus `engine_limits`.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/async_view.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';

class CrewmateUsageScreen extends ConsumerWidget {
  const CrewmateUsageScreen({
    super.key,
    required this.device,
    required this.crewmateId,
    required this.name,
  });

  final MacDevice device;
  final String crewmateId;
  final String name;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = AtlasColors.of(context);
    final key = (device: device, crewmateId: crewmateId);
    final usage = ref.watch(usageProvider(key));
    final limits = ref.watch(engineLimitsProvider(device));
    return Scaffold(
      appBar: AppBar(
        title: Text(context.l10n.mobile_app_usage),
        actions: [
          IconButton(
            tooltip: context.l10n.mobile_app_refresh,
            icon: const Icon(Icons.refresh_rounded),
            onPressed: () {
              ref.invalidate(usageProvider(key));
              ref.invalidate(engineLimitsProvider(device));
            },
          ),
        ],
      ),
      body: AsyncView(
        value: usage,
        errorTitle: context
            .l10n
            .mobile_crew_ops_crewmate_usage_screen_couldn_t_read_usage,
        onRetry: () => ref.invalidate(usageProvider(key)),
        data: (records) {
          final now = DateTime.now();
          final totals = usageTotals(records, now);
          return ListView(
            padding: const EdgeInsets.fromLTRB(
              Space.lg,
              Space.sm,
              Space.lg,
              Space.xxl,
            ),
            children: [
              Text(
                context.l10n
                    .mobile_crew_ops_crewmate_usage_screen_tokens_input_output_its(
                      name,
                    ),
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(color: c.muted),
              ),
              const SizedBox(height: Space.lg),
              Row(
                children: [
                  _Stat(
                    context.l10n.mobile_crew_ops_crewmate_usage_screen_today,
                    fmtTokens(totals.today),
                  ),
                  _Stat('7 days', fmtTokens(totals.week)),
                  _Stat('30 days', fmtTokens(totals.month)),
                ],
              ),
              const SizedBox(height: Space.lg),
              _Bars(usageBuckets(records, now)),
              if (totals.cost > 0) ...[
                const SizedBox(height: Space.md),
                Text(
                  context.l10n
                      .mobile_crew_ops_crewmate_usage_screen_reported_cost_30_days(
                        totals.cost.toStringAsFixed(2),
                      ),
                  style: Theme.of(context).textTheme.bodyMedium!
                      .copyWith(color: c.muted),
                ),
              ],
              if (records.isEmpty)
                Padding(
                  padding: const EdgeInsets.only(top: Space.lg),
                  child: Text(
                    context
                        .l10n
                        .mobile_crew_ops_crewmate_usage_screen_no_usage_recorded_yet,
                    style: Theme.of(context).textTheme.bodyMedium!
                        .copyWith(color: c.muted),
                  ),
                ),
              SectionHeader(
                context
                    .l10n
                    .mobile_crew_ops_crewmate_usage_screen_engine_limits,
              ),
              limits.when(
                loading: () => const LinearProgressIndicator(),
                error: (e, _) => Text(
                  '${e is StateError ? e.message : e}',
                  style: Theme.of(context).textTheme.bodyMedium!
                      .copyWith(color: c.muted),
                ),
                data: (l) => Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    if (l.message.isNotEmpty)
                      Text(
                        l.message,
                        style: Theme.of(context).textTheme.bodyMedium!
                            .copyWith(color: c.muted, height: 1.4),
                      ),
                    for (final e in l.limits.entries)
                      AtlasCard(
                        margin: const EdgeInsets.only(top: Space.sm),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              e.key,
                              style: const TextStyle(
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                            const SizedBox(height: Space.xs),
                            SelectableText(
                              e.value,
                              style: Theme.of(context).textTheme.bodySmall!
                                  .copyWith(
                                    fontFamily: monoFamily,
                                    fontFamilyFallback: monoFallback,
                                    color: c.muted,
                                  ),
                            ),
                          ],
                        ),
                      ),
                  ],
                ),
              ),
            ],
          );
        },
      ),
    );
  }
}

class _Stat extends StatelessWidget {
  const _Stat(this.label, this.value);
  final String label;
  final String value;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Expanded(
      child: AtlasCard(
        margin: const EdgeInsets.only(right: Space.sm),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              value,
              style: Theme.of(context).textTheme.titleLarge!
                  .copyWith(fontWeight: FontWeight.w700),
            ),
            const SizedBox(height: 2),
            Text(
              label,
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.muted),
            ),
          ],
        ),
      ),
    );
  }
}

/// One bar per day, the tallest at full height; a day with nothing is a hairline.
class _Bars extends StatelessWidget {
  const _Bars(this.buckets);
  final List<int> buckets;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final top = buckets.fold<int>(0, (m, v) => v > m ? v : m);
    return Semantics(
      label: context
          .l10n
          .mobile_crew_ops_crewmate_usage_screen_tokens_per_day_last,
      child: SizedBox(
        height: 64,
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.end,
          children: [
            for (final v in buckets)
              Expanded(
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 1),
                  child: Container(
                    height: top == 0 ? 2 : (v / top * 64).clamp(2, 64),
                    decoration: BoxDecoration(
                      color: v == 0 ? c.borderSubtle : c.accent,
                      borderRadius: BorderRadius.circular(2),
                    ),
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }
}
