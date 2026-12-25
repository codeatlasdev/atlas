/// The digests of one crew server, read only: what the crew did in a window from what hostd recorded, a preview of the
/// last day or week, and the digests that were made. The digest is set up at the computer (Settings, Atlas Crew,
/// Digest); a figure the records do not hold has no line here, and the screen says what it never claims.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_digest.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/async_view.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/digest/digest_provider.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/ui/skeleton.dart';

class DigestsScreen extends ConsumerStatefulWidget {
  const DigestsScreen({super.key, required this.device});

  final MacDevice device;

  @override
  ConsumerState<DigestsScreen> createState() => _DigestsScreenState();
}

class _DigestsScreenState extends ConsumerState<DigestsScreen> {
  Duration? _span;

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    final c = AtlasColors.of(context);
    final has = ref.watch(hasDigestsProvider(widget.device));
    return Scaffold(
      appBar: AppBar(title: Text(l10n.mobile_crew_digest_title)),
      body: AsyncView<bool>(
        value: has,
        errorTitle: l10n.mobile_crew_digest_error,
        onRetry: () => ref.invalidate(hasDigestsProvider(widget.device)),
        data: (yes) {
          if (!yes) {
            return EmptyState(
              title: l10n.mobile_crew_digest_title,
              message: l10n.mobile_crew_digest_unsupported,
            );
          }
          final made = ref.watch(digestsProvider(widget.device));
          return ListView(
            padding: const EdgeInsets.fromLTRB(
              Space.lg,
              Space.sm,
              Space.lg,
              Space.xxl,
            ),
            children: [
              Text(
                l10n.mobile_crew_digest_read_only,
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(color: c.muted),
              ),
              const SizedBox(height: Space.md),
              Wrap(
                spacing: Space.sm,
                children: [
                  ChoiceChip(
                    label: Text(l10n.mobile_crew_digest_preview_day),
                    selected: _span == const Duration(days: 1),
                    onSelected: (_) =>
                        setState(() => _span = const Duration(days: 1)),
                  ),
                  ChoiceChip(
                    label: Text(l10n.mobile_crew_digest_preview_week),
                    selected: _span == const Duration(days: 7),
                    onSelected: (_) =>
                        setState(() => _span = const Duration(days: 7)),
                  ),
                ],
              ),
              if (_span != null) _Preview(device: widget.device, span: _span!),
              const SizedBox(height: Space.lg),
              Text(
                l10n.mobile_crew_digest_history,
                style: Theme.of(context).textTheme.titleSmall,
              ),
              const SizedBox(height: Space.xs),
              _Block<List<DigestMade>>(
                value: made,
                errorTitle: l10n.mobile_crew_digest_error,
                onRetry: () => ref.invalidate(digestsProvider(widget.device)),
                data: (list) => list.isEmpty
                    ? Text(l10n.mobile_crew_digest_history_empty)
                    : Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          for (final d in list)
                            if (d.sent && d.report != null)
                              Padding(
                                padding: const EdgeInsets.only(
                                  bottom: Space.md,
                                ),
                                child: ReportView(report: d.report!),
                              )
                            else
                              Padding(
                                padding: const EdgeInsets.only(
                                  bottom: Space.sm,
                                ),
                                child: Text(
                                  l10n.mobile_crew_digest_history_unsent(
                                    whenText(context, d.until),
                                  ),
                                  style: TextStyle(color: c.muted),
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

class _Preview extends ConsumerWidget {
  const _Preview({required this.device, required this.span});

  final MacDevice device;
  final Duration span;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final key = (device: device, span: span);
    final report = ref.watch(reportProvider(key));
    return Padding(
      padding: const EdgeInsets.only(top: Space.md),
      child: _Block<ValueReport>(
        value: report,
        errorTitle: context.l10n.mobile_crew_digest_error,
        onRetry: () => ref.invalidate(reportProvider(key)),
        data: (r) => ReportView(report: r),
      ),
    );
  }
}

/// An [AsyncValue] inside a list: a spinner while it loads, the error and a retry when it fails, else [data].
class _Block<T> extends StatelessWidget {
  const _Block({
    required this.value,
    required this.errorTitle,
    required this.onRetry,
    required this.data,
  });

  final AsyncValue<T> value;
  final String errorTitle;
  final VoidCallback onRetry;
  final Widget Function(T) data;

  @override
  Widget build(BuildContext context) => value.when(
    data: data,
    loading: () => const ListSkeleton(),
    error: (e, _) => Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(errorTitle, style: Theme.of(context).textTheme.titleSmall),
        Text(problemLine(context.l10n, e)),
        TextButton(
          onPressed: onRetry,
          child: Text(context.l10n.mobile_crew_run_retry),
        ),
      ],
    ),
  );
}

/// A date and time (unix seconds) the way this phone writes them.
String whenText(BuildContext context, int unixSeconds) {
  final d = DateTime.fromMillisecondsSinceEpoch(unixSeconds * 1000);
  final loc = MaterialLocalizations.of(context);
  return '${loc.formatShortDate(d)} ${loc.formatTimeOfDay(TimeOfDay.fromDateTime(d))}';
}

/// What a report says: its span, a line for each figure it holds, the files that lost lines, and what it never claims.
class ReportView extends StatelessWidget {
  const ReportView({super.key, required this.report});

  final ValueReport report;

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    final c = AtlasColors.of(context);
    final small = Theme.of(context).textTheme.bodySmall!
        .copyWith(color: c.muted);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          l10n.mobile_crew_digest_window(
            whenText(context, report.from),
            whenText(context, report.until),
          ),
          style: Theme.of(context).textTheme.titleSmall,
        ),
        if (report.capped) Text(l10n.mobile_crew_digest_capped, style: small),
        const SizedBox(height: Space.xs),
        for (final f in report.figures) Text(figureText(l10n, f)),
        for (final p in report.pullRequests)
          Padding(
            padding: const EdgeInsets.only(left: Space.md),
            child: SelectableText(p.url, style: small),
          ),
        for (final p in report.partials)
          Text(
            l10n.mobile_crew_digest_partial(
              p.source,
              whenText(context, p.from),
            ),
            style: small,
          ),
        Text(l10n.mobile_crew_digest_not_measured, style: small),
      ],
    );
  }
}

/// The sentence of one figure; the numbers are in the order the message names them.
String figureText(AppLocalizations l, Figure f) {
  final v = f.v;
  return switch (f.kind) {
    FigureKind.counts => l.mobile_crew_digest_figure_counts(
      v['done']!,
      v['quiet']!,
      v['failed']!,
      v['needs']!,
    ),
    FigureKind.cancelled => l.mobile_crew_digest_figure_cancelled(v['n']!),
    FigureKind.failed => l.mobile_crew_digest_figure_failed(v['n']!),
    FigureKind.needs => l.mobile_crew_digest_figure_needs(v['n']!, v['age']!),
    FigureKind.prs => l.mobile_crew_digest_figure_prs(
      v['n']!,
      v['merged']!,
      v['closed']!,
      v['open']!,
      v['unknown']!,
    ),
    FigureKind.gate => l.mobile_crew_digest_figure_gate(
      v['passed']!,
      v['failed']!,
      v['not_run']!,
    ),
    FigureKind.approvals => l.mobile_crew_digest_figure_approvals(
      v['person']!,
      v['policy']!,
      v['system']!,
      v['expired']!,
    ),
    FigureKind.tokens => l.mobile_crew_digest_figure_tokens(v['tokens']!),
    FigureKind.cost => l.mobile_crew_digest_figure_cost(
      v['usd']!,
      v['usd_turns']!,
      v['turns']!,
    ),
    FigureKind.elapsed => l.mobile_crew_digest_figure_elapsed(
      v['elapsed']!,
      v['n']!,
    ),
    FigureKind.waits => l.mobile_crew_digest_figure_waits(
      v['elapsed']!,
      v['n']!,
      v['m']!,
      v['work']!,
      v['waited']!,
    ),
    FigureKind.skipped => l.mobile_crew_digest_figure_skipped(
      v['skipped']!,
      v['dropped']!,
      v['stops']!,
    ),
  };
}
