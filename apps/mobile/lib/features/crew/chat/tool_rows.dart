/// The tool calls of a task as rows with a status (N2): running, done, failed, each with how long it took. The same
/// rows for every engine (a headless claude, codex or omp through its stream, a terminal agent through its hooks):
/// hostd feeds them from one place (`crew_run`). A failed row and a running one never fold away; the finished ones
/// before the latest few do.
library;

import 'package:flutter/scheduler.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/run/crew_run_provider.dart';
import 'package:atlas_mobile/features/crew/run/crew_text_provider.dart';

/// `340 ms`, `1.3 s`, `2 min`: a call's duration.
String toolDuration(int ms) {
  // i18n-ignore: a unit symbol, the same in every language
  if (ms < 1000) return '$ms ms';
  // i18n-ignore: a unit symbol, the same in every language
  if (ms < 60000) return '${(ms / 1000).toStringAsFixed(1)} s';
  // i18n-ignore: a unit symbol, the same in every language
  return '${(ms / 60000).round()} min';
}

/// The rows of the task's run events when the crew server sends them, else [fallback] (the steps an older server
/// gives). Reads the task's events when the phone has none of them ([recent] tasks only: a thread of fifty does not
/// ask fifty times).
class TaskToolRows extends ConsumerStatefulWidget {
  const TaskToolRows({
    super.key,
    required this.device,
    required this.crewmateId,
    required this.taskId,
    required this.fallback,
    this.recent = false,
    this.gap = 0,
  });

  /// Space under the rows (not under the fallback, which has its own).
  final double gap;
  final MacDevice device;
  final String crewmateId;
  final String taskId;
  final Widget fallback;
  final bool recent;

  @override
  ConsumerState<TaskToolRows> createState() => _TaskToolRowsState();
}

class _TaskToolRowsState extends ConsumerState<TaskToolRows> {
  @override
  void initState() {
    super.initState();
    if (widget.recent) {
      // Not while building: a provider is not changed in the middle of a frame.
      SchedulerBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        ref
            .read(crewRunProvider(widget.device).notifier)
            .ensure(widget.crewmateId, widget.taskId);
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final rows =
        ref
            .watch(
              crewRunProvider(widget.device).select((m) => m[widget.taskId]),
            )
            ?.rows ??
        const <ToolRow>[];
    if (rows.isEmpty) return widget.fallback;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ToolRowsView(rows: rows),
        SizedBox(height: widget.gap),
      ],
    );
  }
}

class ToolRowsView extends StatefulWidget {
  const ToolRowsView({super.key, required this.rows});

  final List<ToolRow> rows;

  /// The latest calls shown while the list is folded.
  static const liveRows = 8;

  @override
  State<ToolRowsView> createState() => _ToolRowsViewState();
}

class _ToolRowsViewState extends State<ToolRowsView> {
  bool _all = false;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l10n = context.l10n;
    final rows = widget.rows;
    final folded = !_all && rows.length > ToolRowsView.liveRows;
    final shown = [
      for (var i = 0; i < rows.length; i++)
        if (!folded ||
            rows[i].status != ToolStatus.ok ||
            i >= rows.length - ToolRowsView.liveRows)
          rows[i],
    ];
    final hidden = rows.length - shown.length;
    final small = Theme.of(context).textTheme.bodySmall!;
    return Semantics(
      container: true,
      label: l10n.mobile_crew_run_tools_title,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: [
          if (hidden > 0)
            InkWell(
              onTap: () => setState(() => _all = true),
              child: Padding(
                padding: const EdgeInsets.only(bottom: Space.xs),
                child: Text(
                  l10n.mobile_crew_run_tools_earlier(hidden),
                  style: small.copyWith(color: c.muted),
                ),
              ),
            ),
          for (final r in shown) _ToolRowTile(row: r, small: small),
        ],
      ),
    );
  }
}

class _ToolRowTile extends StatelessWidget {
  const _ToolRowTile({required this.row, required this.small});

  final ToolRow row;
  final TextStyle small;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l10n = context.l10n;
    final (icon, color, label) = switch (row.status) {
      ToolStatus.running => (null, c.accent, l10n.mobile_crew_run_tool_running),
      ToolStatus.failed => (
        Icons.error_outline_rounded,
        c.error,
        l10n.mobile_crew_run_tool_failed,
      ),
      ToolStatus.ok => (
        Icons.check_rounded,
        c.success,
        l10n.mobile_crew_run_tool_ok,
      ),
    };
    final summary = row.summary;
    return Semantics(
      container: true,
      label: [
        label,
        row.tool,
        ?summary,
        if (row.durationMs != null) toolDuration(row.durationMs!),
      ].join(', '),
      child: ExcludeSemantics(
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: 2),
          child: Row(
            children: [
              SizedBox(
                width: 18,
                height: 18,
                child: icon == null
                    ? Padding(
                        padding: const EdgeInsets.all(3),
                        child: CircularProgressIndicator(
                          strokeWidth: 2,
                          color: color,
                        ),
                      )
                    : Icon(icon, size: 14, color: color),
              ),
              const SizedBox(width: Space.sm),
              Text(
                row.tool,
                style: small.copyWith(
                  fontFamily: 'monospace',
                  fontWeight: FontWeight.w600,
                  color: row.status == ToolStatus.failed ? c.error : c.text,
                ),
              ),
              if (summary != null) ...[
                const SizedBox(width: Space.sm),
                Flexible(
                  child: Text(
                    summary,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: small.copyWith(
                      color: row.status == ToolStatus.failed
                          ? c.error
                          : c.muted,
                    ),
                  ),
                ),
              ],
              if (row.durationMs != null) ...[
                const SizedBox(width: Space.sm),
                Text(
                  toolDuration(row.durationMs!),
                  style: small.copyWith(color: c.faint),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

/// The reply of a running task as the crewmate writes it (`crew_text`, R12): plain text under the tool rows, read
/// again from hostd when the thread opens on a reply already half written. Nothing until the first word; the settled
/// reply replaces it once the task is done (markdown is rendered once, not per chunk).
class LiveReply extends ConsumerStatefulWidget {
  const LiveReply({
    super.key,
    required this.device,
    required this.crewmateId,
    required this.taskId,
  });

  final MacDevice device;
  final String crewmateId;
  final String taskId;

  @override
  ConsumerState<LiveReply> createState() => _LiveReplyState();
}

class _LiveReplyState extends ConsumerState<LiveReply> {
  @override
  void initState() {
    super.initState();
    // Not while building: a provider is not changed in the middle of a frame.
    SchedulerBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      ref
          .read(crewTextProvider(widget.device).notifier)
          .ensure(widget.crewmateId, widget.taskId);
    });
  }

  @override
  Widget build(BuildContext context) {
    final text = ref.watch(
      crewTextProvider(widget.device).select((m) => m[widget.taskId]?.live),
    );
    if (text == null) return const SizedBox.shrink();
    final c = AtlasColors.of(context);
    return Padding(
      padding: const EdgeInsets.only(top: Space.sm),
      child: Text(
        text,
        style: Theme.of(context).textTheme.titleMedium!
            .copyWith(color: c.text, height: 1.45, fontWeight: FontWeight.w400),
      ),
    );
  }
}
