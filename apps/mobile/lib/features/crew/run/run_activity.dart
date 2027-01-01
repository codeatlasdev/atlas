/// A task's run in the crew chat, on a crew server that says what it is doing: the steps as sentences, the pictures in
/// their step, one line per helper, the settled turn folded, and one live row. Nothing moves or repaints unless an
/// event arrived, bar the clock of the live row, once a second while it is on screen.
library;

import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/markdown/atlas_markdown.dart';
import 'package:atlas_mobile/core/ui/motion_size.dart';
import 'package:atlas_mobile/core/ui/route_page.dart';
import 'package:atlas_mobile/features/chat/chat_screen.dart';
import 'package:atlas_mobile/features/crew/crew_text.dart';
import 'package:atlas_mobile/features/crew/run/crew_run_provider.dart';
import 'package:atlas_mobile/features/crew/run/crew_text_provider.dart';
import 'package:atlas_mobile/features/crew/run/run_pictures.dart';
import 'package:atlas_mobile/features/crew/run/run_view.dart';
import 'package:atlas_mobile/features/crew/run/run_words.dart';
import 'package:atlas_mobile/core/protocol/chat_wire.dart' show saidNotice;
import 'package:atlas_mobile/features/agents/timeline/chat_messages.dart';

TurnState turnStateOf(CrewmateTask t) => switch (t.state) {
  'done' => TurnState.done,
  'failed' => TurnState.failed,
  'cancelled' => TurnState.cancelled,
  'waiting_action' => TurnState.waiting,
  _ => TurnState.running,
};

/// "Read 3 files, edited 1 file, 1 call failed".
String sentenceText(AppLocalizations l, List<ToolRow> calls) {
  final parts = [
    for (final (kind, n) in countsOf(calls))
      switch (kind) {
        StepKind.read => l.mobile_crew_activity_count_read(n),
        StepKind.edit => l.mobile_crew_activity_count_edit(n),
        StepKind.run => l.mobile_crew_activity_count_run(n),
        StepKind.search => l.mobile_crew_activity_count_search(n),
        StepKind.web => l.mobile_crew_activity_count_web(n),
        StepKind.other => l.mobile_crew_activity_count_other(n),
      },
  ];
  final failed = calls.where((c) => c.status == ToolStatus.failed).length;
  if (failed > 0) parts.add(l.mobile_crew_activity_count_failed(failed));
  return [
    parts.first,
    for (final p in parts.skip(1)) '${p[0].toLowerCase()}${p.substring(1)}',
  ].join(', ');
}

class RunActivity extends ConsumerStatefulWidget {
  const RunActivity({
    super.key,
    required this.device,
    required this.crewmateId,
    required this.task,
    this.asked = false,
  });

  final MacDevice device;
  final String crewmateId;
  final CrewmateTask task;

  /// A call of this task waits for a person.
  final bool asked;

  @override
  ConsumerState<RunActivity> createState() => _RunActivityState();
}

class _RunActivityState extends ConsumerState<RunActivity> {
  bool get _running => const {
    TurnState.running,
    TurnState.waiting,
  }.contains(turnStateOf(widget.task));

  @override
  void initState() {
    super.initState();
    if (!_running) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      ref
          .read(crewTextProvider(widget.device).notifier)
          .ensure(widget.crewmateId, widget.task.id);
      unawaited(
        ref
            .read(crewRunProvider(widget.device).notifier)
            .comeBack(widget.crewmateId, widget.task.id),
      );
    });
  }

  @override
  Widget build(BuildContext context) {
    final task = widget.task;
    final run =
        ref.watch(crewRunProvider(widget.device).select((m) => m[task.id])) ??
        const RunState();
    final writing = _running
        ? ref.watch(
            crewTextProvider(widget.device).select((m) {
              final last = m[task.id]?.messages.lastOrNull;
              return last == null || last.text.isEmpty
                  ? null
                  : (id: last.id, text: last.text);
            }),
          )
        : null;
    final live =
        writing != null &&
            !run.items.any((i) => i is MessageItem && i.id == writing.id)
        ? writing.text
        : null;
    final startedAt = task.startedAt == null ? null : task.startedAt! * 1000;
    final view = viewRun(
      run,
      turnStateOf(task),
      liveText: live != null,
      asked: widget.asked || (task.ask?.isOpen ?? false),
      startedAt: startedAt,
    );
    final calls = {for (final r in run.rows) r.callId: r};
    Shot shot(PictureItem p) => Shot(
      device: widget.device,
      crewmateId: widget.crewmateId,
      taskId: task.id,
      picture: p,
      call: calls[p.callId],
    );
    return RunBlocks(
      view: view,
      run: run,
      running: _running,
      live: live,
      from: task.startedAt,
      to: task.finishedAt,
      state: turnStateOf(task),
      pictures: (pictures, {required stage}) => stage
          ? PictureStage(shots: [...pictures.map(shot)])
          : PictureStrip(shots: [...pictures.map(shot)]),
      openChild: (child) =>
          child.crewmateId == null || child.taskId == null
          ? null
          : () => pushScreen<void>(
              context,
              ChatScreen.crewmate(
                device: widget.device,
                crewmateId: child.crewmateId!,
                scrollToTaskId: child.taskId,
              ),
            ),
    );
  }
}

/// A turn's run as it is drawn, a crewmate's task and a chat's turn alike: what it says, what it did, its helpers
/// and the one live row.
class RunBlocks extends StatefulWidget {
  const RunBlocks({
    super.key,
    required this.view,
    required this.run,
    required this.running,
    required this.state,
    required this.pictures,
    required this.openChild,
    this.live,
    this.from,
    this.to,
  });

  final RunView view;
  final RunState run;
  final bool running;
  final TurnState state;

  /// The words of a message still being written.
  final String? live;

  /// Seconds since the epoch.
  final int? from;
  final int? to;
  final Widget Function(List<PictureItem> pictures, {required bool stage})
  pictures;

  /// Opens a helper's own run; null when it has none to open.
  final VoidCallback? Function(ChildItem child) openChild;

  @override
  State<RunBlocks> createState() => _RunBlocksState();
}

class _RunBlocksState extends State<RunBlocks> {
  /// The sentences, folds and helpers the person opened.
  final _open = <String>{};

  void _toggle(String key) =>
      setState(() => _open.remove(key) || _open.add(key));

  @override
  Widget build(BuildContext context) {
    final view = widget.view;
    final live = widget.live;
    final header = _header(context, view, widget.run);
    final away = widget.running ? widget.run.away : null;
    return MotionSize(
      alignment: Alignment.topLeft,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          ?header,
          for (final b in view.blocks)
            Padding(
              padding: const EdgeInsets.only(top: Space.sm),
              child: _block(context, b, view),
            ),
          if (live != null)
            Padding(
              padding: const EdgeInsets.only(top: Space.sm),
              child: Text(live, style: _body(context)),
            ),
          if (away != null)
            Padding(
              padding: const EdgeInsets.only(top: Space.sm),
              child: _muted(context, _awayText(context.l10n, away)),
            ),
          if (view.live != null)
            Padding(
              padding: const EdgeInsets.only(top: Space.sm),
              child: _LiveRow(live: view.live!),
            ),
        ],
      ),
    );
  }

  TextStyle _body(BuildContext context) =>
      Theme.of(context).textTheme.bodyLarge!
          .copyWith(color: AtlasColors.of(context).text, height: 1.45);

  Widget _muted(BuildContext context, String text, {Color? color}) => Text(
    text,
    style: Theme.of(context).textTheme.bodyMedium!
        .copyWith(color: color ?? AtlasColors.of(context).muted),
  );

  String _awayText(AppLocalizations l, RunAway a) => a.pictures == 0
      ? l.mobile_crew_activity_away_steps(a.steps)
      : a.steps == 0
      ? l.mobile_crew_activity_away_pictures(a.pictures)
      : l.mobile_crew_activity_away_both(a.steps, a.pictures);

  /// "Working for 12s", or how the turn ended; no time when either end was not seen, and none twice with the fold.
  Widget? _header(BuildContext context, RunView view, RunState run) {
    final l = context.l10n;
    final full = run.context;
    String? percent;
    if (full != null && full.max > 0) {
      percent = l.mobile_crew_activity_context(
        (full.used * 100 / full.max).round(),
      );
    }
    if (widget.running) {
      final since = widget.from;
      if (since == null) {
        return percent == null ? null : _muted(context, percent);
      }
      return _Clock(
        builder: (context) => _muted(
          context,
          [
            l.mobile_crew_activity_working_for(
              crewElapsed(since, DateTime.now()),
            ),
            ?percent,
          ].join(' · '),
        ),
      );
    }
    if (view.blocks.any((b) => b is FoldBlock)) return null;
    final from = widget.from, to = widget.to;
    if (from == null || to == null) return null;
    final time = crewElapsed(
      from,
      DateTime.fromMillisecondsSinceEpoch(to * 1000),
    );
    return _muted(context, switch (widget.state) {
      TurnState.failed => l.mobile_crew_activity_failed_after(time),
      TurnState.cancelled => l.mobile_crew_activity_stopped_after(time),
      _ => l.mobile_crew_activity_worked_for(time),
    });
  }

  Widget _block(BuildContext context, Block block, RunView view) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    switch (block) {
      case MessageBlock(:final message):
        return AtlasMarkdown(
          message.truncated ? '${message.text}…' : message.text,
          style: _body(context),
        );
      case StepsBlock():
        return _steps(context, block, view);
      case ChildBlock():
        return _child(context, block, view);
      case NoticeBlock(:final notice) when notice.code == saidNotice:
        return UserBubble(notice.params['text'] ?? '');
      case NoticeBlock(:final notice):
        return _muted(context, switch (notice.code) {
          'compaction' => l.mobile_crew_activity_notice_compaction,
          'retry_fallback' => l.mobile_crew_activity_notice_fallback(
            notice.params['to'] ?? '',
          ),
          'session_restarted' => l.mobile_crew_activity_notice_restarted,
          _ => l.mobile_crew_activity_notice_dialog,
        });
      case StripBlock(:final pictures):
        return widget.pictures(pictures, stage: false);
      case StageBlock(:final pictures):
        return widget.pictures(pictures, stage: true);
      case FoldBlock():
        final from = widget.from, to = widget.to;
        final line = [
          from == null || to == null
              ? l.mobile_crew_activity_worked
              : l.mobile_crew_activity_worked_for(
                  crewElapsed(
                    from,
                    DateTime.fromMillisecondsSinceEpoch(to * 1000),
                  ),
                ),
          l.mobile_crew_activity_steps(block.steps),
          if (block.files > 0)
            '${l.mobile_crew_activity_files(block.files)} +${block.added} −${block.removed}',
        ].join(' · ');
        final open = _open.contains('fold');
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _Press(line: line, open: open, onTap: () => _toggle('fold')),
            if (open)
              for (final b in block.blocks)
                Padding(
                  padding: const EdgeInsets.only(left: Space.md),
                  // Their pictures are in the strip under the fold.
                  child: _block(
                    context,
                    b is StepsBlock ? StepsBlock(b.calls, const []) : b,
                    view,
                  ),
                ),
          ],
        );
      case CutBlock():
        return _muted(context, l.mobile_crew_activity_cut, color: c.warning);
    }
  }

  Widget _call(BuildContext context, ToolRow r, RunView view) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final failed = r.status == ToolStatus.failed;
    final cut = view.unfinished.contains(r.callId);
    final text = cut
        ? l.mobile_crew_activity_call_cut(subjectOf(r))
        : failed
        ? l.mobile_crew_activity_call_failed(subjectOf(r))
        : r.status == ToolStatus.running
        ? doingText(l, r)
        : doneText(l, r);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 2),
      child: Text(
        text,
        maxLines: 2,
        overflow: TextOverflow.ellipsis,
        style: Theme.of(context).textTheme.bodyMedium!.copyWith(
          color: failed
              ? c.error
              : cut
              ? c.warning
              : c.muted,
        ),
      ),
    );
  }

  Widget _steps(BuildContext context, StepsBlock b, RunView view) {
    final first = b.calls.first;
    final key = 's:${first.callId}:${first.seq}';
    final open = _open.contains(key);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (b.calls.length == 1)
          _call(context, first, view)
        else ...[
          _Press(
            line: sentenceText(context.l10n, b.calls),
            open: open,
            onTap: () => _toggle(key),
          ),
          for (final r in b.calls)
            if (open ||
                r.status == ToolStatus.failed ||
                view.unfinished.contains(r.callId))
              Padding(
                padding: const EdgeInsets.only(left: Space.md),
                child: _call(context, r, view),
              ),
        ],
        if (b.pictures.isNotEmpty)
          Padding(
            padding: const EdgeInsets.only(top: Space.xs),
            child: widget.pictures(b.pictures, stage: false),
          ),
      ],
    );
  }

  Widget _child(BuildContext context, ChildBlock b, RunView view) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final child = b.child;
    final now = b.now;
    // A helper does not outlive its turn: one the events left open ended unseen.
    final gone = child.alive && !widget.running && child.kind != 'background';
    final state = switch (gone ? 'unknown' : child.state) {
      'running' => l.mobile_crew_activity_child_running,
      'waiting' => l.mobile_crew_activity_child_waiting,
      'done' => l.mobile_crew_activity_child_done,
      'failed' => l.mobile_crew_activity_child_failed,
      'cancelled' => l.mobile_crew_activity_child_cancelled,
      _ => l.mobile_crew_activity_child_unknown,
    };
    final doing = child.alive && now != null
        ? doingText(l, now)
        : child.title ?? child.agent;
    final open_ = widget.openChild(child);
    final ownRun = open_ != null;
    final key = 'c:${child.id}';
    final open = _open.contains(key);
    // While it runs the mark says so: no word for it.
    final running = child.state == 'running' && !gone;
    Widget line(String time) => _Press(
      line: [
        child.name,
        ?doing,
        if (!running) state,
        if (time.isNotEmpty) time,
      ].join(' · '),
      mark: running,
      said: running ? state : null,
      open: open,
      icon: ownRun ? Icons.chevron_right_rounded : null,
      color: child.state == 'failed' ? c.error : null,
      label: ownRun ? l.mobile_crew_activity_child_open(child.name) : null,
      onTap: ownRun
          ? open_
          : b.calls.isEmpty
          ? null
          : () => _toggle(key),
    );
    // A time under a second, or one nobody saw end, is not said.
    String took(int? end) => end == null || end - child.at < 1000
        ? ''
        : crewElapsed(
            child.at ~/ 1000,
            DateTime.fromMillisecondsSinceEpoch(end),
          );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (child.alive && !gone)
          _Clock(
            builder: (_) => line(took(DateTime.now().millisecondsSinceEpoch)),
          )
        else
          line(took(child.endedAt)),
        if (open)
          for (final r in b.calls)
            Padding(
              padding: const EdgeInsets.only(left: Space.md),
              child: _call(context, r, view),
            ),
      ],
    );
  }
}

/// A line that opens: at least 40 high, said as a button when it does something.
class _Press extends StatelessWidget {
  const _Press({
    required this.line,
    required this.open,
    required this.onTap,
    this.icon,
    this.color,
    this.label,
    this.mark = false,
    this.said,
  });

  /// The still dot of something that runs, and the word a screen reader hears for it.
  final bool mark;
  final String? said;
  final String line;
  final bool open;
  final VoidCallback? onTap;
  final IconData? icon;
  final Color? color;
  final String? label;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Semantics(
      container: true,
      button: onTap != null,
      expanded: onTap == null || icon != null ? null : open,
      hint: label,
      value: said,
      child: InkWell(
        onTap: onTap,
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 40),
          child: Row(
            children: [
              if (mark)
                Padding(
                  padding: const EdgeInsets.only(right: Space.sm),
                  child: Icon(Icons.circle, size: 8, color: c.accent),
                ),
              Expanded(
                child: Text(
                  line,
                  maxLines: 3,
                  overflow: TextOverflow.ellipsis,
                  style: Theme.of(context).textTheme.bodyMedium!
                      .copyWith(color: color ?? c.muted),
                ),
              ),
              if (onTap != null)
                Icon(
                  icon ??
                      (open
                          ? Icons.keyboard_arrow_up_rounded
                          : Icons.keyboard_arrow_down_rounded),
                  size: 18,
                  color: c.faint,
                ),
            ],
          ),
        ),
      ),
    );
  }
}

/// The one live row: a still mark (nothing loops), what is being done, and its own clock after three seconds. Calls
/// that run at once each have a line, three at most.
class _LiveRow extends StatelessWidget {
  const _LiveRow({required this.live});
  final Live live;

  static const _lines = 3;

  String _words(AppLocalizations l, int now) {
    final since = live.since;
    return switch (live.kind) {
      LiveKind.needsYou => l.mobile_crew_activity_needs_you,
      LiveKind.queued => l.mobile_crew_activity_queued,
      LiveKind.child => l.mobile_crew_activity_child,
      LiveKind.retrying => _retrying(l, live.retry!, now),
      LiveKind.compacting => l.mobile_crew_activity_compacting,
      LiveKind.call => doingText(l, live.calls.first),
      LiveKind.writing => l.mobile_crew_activity_writing,
      LiveKind.quiet => l.mobile_crew_activity_quiet(
        crewElapsed(since! ~/ 1000, DateTime.fromMillisecondsSinceEpoch(now)),
      ),
      LiveKind.thinking => l.mobile_crew_activity_thinking,
      LiveKind.working => l.mobile_crew_activity_working,
    };
  }

  static String _retrying(
    AppLocalizations l,
    ({RunRetrying event, int at}) r,
    int now,
  ) {
    final secs = (r.at + r.event.delayMs - now) ~/ 1000;
    return secs > 0
        ? l.mobile_crew_activity_retrying_in(secs, r.event.attempt, r.event.max)
        : l.mobile_crew_activity_retrying(r.event.attempt, r.event.max);
  }

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final style = Theme.of(context).textTheme.bodyMedium!.copyWith(
      color: live.kind == LiveKind.needsYou ? c.warning : c.accent,
      fontWeight: FontWeight.w600,
    );
    return _Clock(
      builder: (context) {
        final l = context.l10n;
        final now = DateTime.now().millisecondsSinceEpoch;
        String clock(int? since) => since == null || now - since < 3000
            ? ''
            : ' · ${crewElapsed(since ~/ 1000, DateTime.fromMillisecondsSinceEpoch(now))}';
        // The quiet row already says its time; calls, thought, compaction and helpers add theirs after three seconds.
        const timed = {
          LiveKind.call,
          LiveKind.thinking,
          LiveKind.compacting,
          LiveKind.child,
        };
        final own = timed.contains(live.kind) ? clock(live.since) : '';
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(Icons.circle, size: 8, color: style.color),
                const SizedBox(width: Space.sm),
                Expanded(
                  child: Text(
                    '${_words(l, now)}$own',
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: style,
                  ),
                ),
              ],
            ),
            for (final r in live.calls.skip(1).take(_lines - 1))
              Padding(
                padding: const EdgeInsets.only(left: Space.lg),
                child: Text(
                  '${doingText(l, r)}${clock(r.startedAt)}',
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: style,
                ),
              ),
            if (live.calls.length > _lines)
              Padding(
                padding: const EdgeInsets.only(left: Space.lg),
                child: Text(
                  l.mobile_crew_activity_more(live.calls.length - _lines),
                  style: style,
                ),
              ),
          ],
        );
      },
    );
  }
}

/// Builds again once a second while on screen (not while another route covers it).
class _Clock extends StatefulWidget {
  const _Clock({required this.builder});
  final WidgetBuilder builder;

  @override
  State<_Clock> createState() => _ClockState();
}

class _ClockState extends State<_Clock> {
  Timer? _tick;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (TickerMode.valuesOf(context).enabled) {
      _tick ??= Timer.periodic(
        const Duration(seconds: 1),
        (_) => setState(() {}),
      );
    } else {
      _tick?.cancel();
      _tick = null;
    }
  }

  @override
  void dispose() {
    _tick?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.builder(context);
}
