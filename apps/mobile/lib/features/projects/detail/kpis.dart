import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/projects/project_metrics.dart';

/// The project's numbers: running services, errors, restarts, memory and CPU. Laid out inside the header's
/// status panel (it draws no card of its own).
class ProjectKpis extends StatelessWidget {
  const ProjectKpis({super.key, required this.snap});
  final ProjectSnapshot snap;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final mem = snap.memMb >= 1024
        // i18n-ignore: a unit symbol, the same in every language
        ? '${(snap.memMb / 1024).toStringAsFixed(1)} GB'
        : context.l10n.mobile_crew_ops_crew_resources_screen_mb(
            snap.memMb.round(),
          );
    // A project you stopped is not an alarm: 0/6 is red only while it runs with services down, and memory and
    // CPU of nothing are a dash, not "0 MB".
    final down = snap.running && snap.upCount < snap.services.length;
    // (label, value, colour when it needs attention)
    final items = [
      (
        context.l10n.mobile_agents_tree_status_running,
        '${snap.upCount}/${snap.services.length}',
        down ? c.error : null,
      ),
      (
        context.l10n.mobile_projects_kpis_errors,
        '${snap.errors5m}',
        snap.errors5m > 0 ? c.warning : null,
      ),
      (
        context.l10n.mobile_projects_kpis_restarts,
        '${snap.restarts}',
        snap.restarts > 0 ? c.warning : null,
      ),
      (
        context.l10n.mobile_projects_kpis_memory,
        snap.running ? mem : '—',
        null,
      ),
      // i18n-ignore: an acronym, the same in every language
      ('CPU', snap.running ? '${snap.cpu.round()}%' : '—', null),
    ];
    // Every number in sight, never scrolled sideways. In one line each takes its own width, spread across the
    // panel; when they do not fit (a narrow phone, large text) they line up in rows of three, so no number ends
    // up alone on a line.
    return LayoutBuilder(
      builder: (context, box) {
        final fits = _oneLine(context, items) <= box.maxWidth;
        final third = (box.maxWidth - 2 * Space.md) / 3;
        return SizedBox(
          width: double.infinity,
          child: Wrap(
            alignment: fits ? WrapAlignment.spaceBetween : WrapAlignment.start,
            spacing: Space.md,
            runSpacing: Space.md,
            children: [
              for (final (label, value, alert) in items)
                SizedBox(
                  width: fits ? null : third,
                  child: _Kpi(label: label, value: value, alert: alert),
                ),
            ],
          ),
        );
      },
    );
  }

  /// The width the numbers take side by side.
  double _oneLine(BuildContext context, List<(String, String, Color?)> items) {
    final t = Theme.of(context).textTheme;
    final painter = TextPainter(
      textDirection: Directionality.of(context),
      textScaler: MediaQuery.textScalerOf(context),
    );
    double width(String text, TextStyle style) {
      painter
        ..text = TextSpan(text: text, style: style)
        ..layout();
      return painter.width;
    }

    var total = Space.md * (items.length - 1);
    for (final (label, value, _) in items) {
      total += math.max(
        width(label, t.labelSmall!),
        width(value, t.titleLarge!.copyWith(fontWeight: FontWeight.w700)),
      );
    }
    painter.dispose();
    return total;
  }
}

class _Kpi extends StatelessWidget {
  const _Kpi({required this.label, required this.value, this.alert});
  final String label;
  final String value;

  /// The value's colour when it needs attention.
  final Color? alert;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final t = Theme.of(context).textTheme;
    return Semantics(
      label: '$label: $value',
      excludeSemantics: true,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          AnimatedSwitcher(
            duration: Motion.reduced(context) ? Duration.zero : Motion.normal,
            transitionBuilder: (w, a) => FadeTransition(opacity: a, child: w),
            child: Text(
              value,
              key: ValueKey(value),
              maxLines: 1,
              style: t.titleLarge!.copyWith(
                fontWeight: FontWeight.w700,
                color: alert ?? c.text,
                fontFeatures: const [FontFeature.tabularFigures()],
              ),
            ),
          ),
          const SizedBox(height: 2),
          Text(
            label,
            maxLines: 1,
            style: t.labelSmall!.copyWith(color: c.muted),
          ),
        ],
      ),
    );
  }
}
