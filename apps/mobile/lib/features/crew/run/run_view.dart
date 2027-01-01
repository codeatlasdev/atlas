/// A task's run as the blocks the thread draws, in order, and the one live row (contract T1 to T8). Pure: the tests
/// feed it hostd's own fixtures.
library;

import 'package:atlas_mobile/core/protocol/crew_run.dart';

/// Where the task is, as the thread knows it (the task record wins over the events).
enum TurnState { running, waiting, done, failed, cancelled }

sealed class Block {
  const Block();
}

class MessageBlock extends Block {
  const MessageBlock(this.message);
  final MessageItem message;
}

/// Adjacent finished calls (one shows itself), with the pictures they returned.
class StepsBlock extends Block {
  const StepsBlock(this.calls, this.pictures);
  final List<ToolRow> calls;
  final List<PictureItem> pictures;
}

class ChildBlock extends Block {
  const ChildBlock(this.child, this.calls);
  final ChildItem child;

  /// The child's own calls.
  final List<ToolRow> calls;

  ToolRow? get now {
    for (final c in calls.reversed) {
      if (c.status == ToolStatus.running) return c;
    }
    return null;
  }
}

class NoticeBlock extends Block {
  const NoticeBlock(this.notice);
  final NoticeItem notice;
}

/// Settled pictures that belong to no step's line, and a folded turn's: never inside a fold.
class StripBlock extends Block {
  const StripBlock(this.pictures);
  final List<PictureItem> pictures;
}

/// The pictures of what is happening now, the newest large.
class StageBlock extends Block {
  const StageBlock(this.pictures);
  final List<PictureItem> pictures;
}

/// The steps of a turn that settled well, as one line.
class FoldBlock extends Block {
  const FoldBlock(
    this.blocks,
    this.steps,
    this.files,
    this.added,
    this.removed,
  );

  /// The folded sentences and the helpers that finished well.
  final List<Block> blocks;
  final int steps;
  final int files;
  final int added;
  final int removed;
}

/// The turn ended with calls still open.
class CutBlock extends Block {
  const CutBlock();
}

enum LiveKind {
  needsYou,
  queued,
  child,
  retrying,
  compacting,
  call,
  writing,
  quiet,
  thinking,
  working,
}

class Live {
  const Live(this.kind, {this.calls = const [], this.since, this.retry});
  final LiveKind kind;

  /// Every call running at once, the newest first (`call` only).
  final List<ToolRow> calls;

  /// Milliseconds since the epoch: what the clock of the row counts from.
  final int? since;
  final ({RunRetrying event, int at})? retry;
}

class RunView {
  const RunView(this.blocks, this.live, {this.unfinished = const {}});
  final List<Block> blocks;

  /// Present while the turn is not over: the last row.
  final Live? live;

  /// The calls a settled turn left open: they did not finish.
  final Set<String> unfinished;
}

/// What kind of work a call is, from hostd's verb (else unknown).
enum StepKind { read, edit, run, search, web, other }

StepKind stepKind(ToolRow r) => switch (r.verb) {
  'read' => StepKind.read,
  'edit' || 'write' => StepKind.edit,
  'run' => StepKind.run,
  'search' => StepKind.search,
  'fetch' || 'browse' => StepKind.web,
  _ => StepKind.other,
};

/// The counts of a sentence, in order of first use. A file read or edited twice counts once.
List<(StepKind, int)> countsOf(Iterable<ToolRow> calls) {
  final by = <StepKind, Set<String>>{};
  for (final c in calls) {
    final kind = stepKind(c);
    final once = kind == StepKind.read || kind == StepKind.edit;
    by.putIfAbsent(kind, () => {}).add(once ? c.summary ?? c.callId : c.callId);
  }
  return [for (final e in by.entries) (e.key, e.value.length)];
}

/// The files the calls changed, and the lines they show: a failed call changed nothing.
({int files, int added, int removed}) filesOf(Iterable<ToolRow> calls) {
  final paths = <String>{};
  var added = 0, removed = 0;
  for (final c in calls) {
    if (c.status == ToolStatus.failed) continue;
    for (final f in c.files) {
      if (!isFilePath(f.path)) continue;
      paths.add(f.path);
      added += f.added ?? 0;
      removed += f.removed ?? 0;
    }
  }
  return (files: paths.length, added: added, removed: removed);
}

/// [run] as blocks. [liveText]: a message is being written that no event has settled yet. [asked]: the task waits for
/// a person. [startedAt]: when the task began, milliseconds.
RunView viewRun(
  RunState run,
  TurnState state, {
  bool liveText = false,
  bool asked = false,
  int? startedAt,
}) {
  final running = state == TurnState.running || state == TurnState.waiting;
  final folding = state == TurnState.done;
  final items = run.items;
  final children = {
    for (final i in items)
      if (i is ChildItem) i.id,
  };
  final (:inChild, :open) = _calls(items, children);
  final staged = running ? _staged(items, open) : const <PictureItem>{};
  final byCall = _picturesByCall(items, staged);

  final blocks = <Block>[];
  var pending = <ToolRow>[];
  List<PictureItem> picturesOf(List<ToolRow> calls) => [
    for (final c in calls) ...?byCall.remove(c.callId),
  ];
  void flush() {
    if (pending.isEmpty) return;
    blocks.add(StepsBlock(pending, picturesOf(pending)));
    pending = [];
  }

  for (final i in items) {
    if (i.parent != null && children.contains(i.parent)) continue;
    switch (i) {
      case ToolRow():
        // An open call of a running turn is the live row's; the call that spawned a child is the child's row.
        if ((running && i.status == ToolStatus.running) ||
            children.contains(i.callId)) {
          continue;
        }
        // What failed or did not finish stays in sight on its own.
        if ((folding && i.status == ToolStatus.failed) ||
            (!running && i.status == ToolStatus.running)) {
          flush();
          blocks.add(StepsBlock([i], picturesOf([i])));
        } else {
          pending.add(i);
        }
      case MessageItem():
        // The answer of a settled turn is the task's reply, drawn under this.
        if (i.text.isEmpty || (folding && i.last)) continue;
        flush();
        blocks.add(MessageBlock(i));
      case ChildItem():
        flush();
        blocks.add(ChildBlock(i, inChild[i.id] ?? const []));
      case NoticeItem():
        flush();
        blocks.add(NoticeBlock(i));
      case PictureItem():
        if (i.callId != null || i.origin == 'person' || staged.contains(i)) {
          continue;
        }
        flush();
        final last = blocks.lastOrNull;
        if (last is StripBlock) {
          last.pictures.add(i);
        } else {
          blocks.add(StripBlock([i]));
        }
    }
  }
  flush();
  // Pictures of a call that has no line (open, or inside a child): still in sight.
  final loose = [for (final p in byCall.values) ...p];
  if (loose.isNotEmpty) blocks.add(StripBlock(loose));

  if (folding) _fold(blocks);
  if (state == TurnState.failed && open.isNotEmpty) {
    blocks.add(const CutBlock());
  }
  if (staged.isNotEmpty) {
    blocks.add(
      StageBlock([
        for (final i in items)
          if (i is PictureItem && staged.contains(i)) i,
      ]),
    );
  }
  return RunView(
    blocks,
    running ? _live(run, state, liveText, asked, startedAt, children) : null,
    unfinished: running ? const {} : open,
  );
}

/// The calls of each child, and the ids of the calls still open.
({Map<String, List<ToolRow>> inChild, Set<String> open}) _calls(
  List<RunItem> items,
  Set<String> children,
) {
  final inChild = <String, List<ToolRow>>{};
  final open = <String>{};
  for (final i in items) {
    if (i is! ToolRow) continue;
    if (i.status == ToolStatus.running) open.add(i.callId);
    if (children.contains(i.parent)) {
      inChild.putIfAbsent(i.parent!, () => []).add(i);
    }
  }
  return (inChild: inChild, open: open);
}

/// The settled pictures of each call: they ride on its step's line.
Map<String, List<PictureItem>> _picturesByCall(
  List<RunItem> items,
  Set<PictureItem> staged,
) {
  final byCall = <String, List<PictureItem>>{};
  for (final i in items) {
    if (i is PictureItem &&
        i.origin != 'person' &&
        i.callId != null &&
        !staged.contains(i)) {
      byCall.putIfAbsent(i.callId!, () => []).add(i);
    }
  }
  return byCall;
}

/// The pictures on stage: of a call still open, or with nothing done after them.
Set<PictureItem> _staged(List<RunItem> items, Set<String> open) {
  final staged = <PictureItem>{};
  var trailing = true;
  for (final i in items.reversed) {
    if (i is PictureItem) {
      if (i.origin != 'person' &&
          (i.callId == null ? trailing : open.contains(i.callId))) {
        staged.add(i);
      }
    } else if (i is MessageItem || i is ToolRow) {
      trailing = false;
    }
  }
  return staged;
}

/// The steps of a turn that settled well as one line where the work began, its pictures in a strip under it, then
/// what failed. A helper that finished well is inside the fold.
void _fold(List<Block> blocks) {
  bool failed(Block b) =>
      b is StepsBlock &&
      b.calls.length == 1 &&
      b.calls.first.status == ToolStatus.failed;
  final folded = [
    for (final b in blocks)
      if ((b is StepsBlock && !failed(b)) ||
          (b is ChildBlock && b.child.state == 'done'))
        b,
  ];
  final steps = folded.whereType<StepsBlock>();
  final calls = [for (final b in steps) ...b.calls];
  // A helper alone is its own line: there is no work to fold it into.
  if (calls.isEmpty) return;
  final alone = [...blocks.where(failed)];
  final at = blocks.indexWhere((b) => b is StepsBlock || b is ChildBlock);
  final pictures = [for (final b in steps) ...b.pictures];
  final f = filesOf(calls);
  blocks.removeWhere((b) => folded.contains(b) || alone.contains(b));
  blocks.insertAll(at, [
    FoldBlock(folded, calls.length, f.files, f.added, f.removed),
    if (pictures.isNotEmpty) StripBlock(pictures),
    ...alone,
  ]);
}

/// Exactly one, by priority (T2).
Live _live(
  RunState run,
  TurnState state,
  bool liveText,
  bool asked,
  int? startedAt,
  Set<String> children,
) {
  if (asked || run.held.isNotEmpty) return const Live(LiveKind.needsYou);
  final on = run.phase == 'waiting' ? run.waitingOn : null;
  if (on == 'question' || on == 'card' || on == 'call') {
    return const Live(LiveKind.needsYou);
  }
  if (run.phase == 'queued') return const Live(LiveKind.queued);
  if (on == 'child') return Live(LiveKind.child, since: startedAt);
  if (run.retry != null) return Live(LiveKind.retrying, retry: run.retry);
  if (run.compacting != null) {
    return Live(LiveKind.compacting, since: run.compacting);
  }
  final calls = [
    for (final i in run.items.reversed)
      if (i is ToolRow &&
          i.status == ToolStatus.running &&
          !children.contains(i.parent) &&
          !children.contains(i.callId))
        i,
  ];
  if (calls.isNotEmpty) {
    return Live(LiveKind.call, calls: calls, since: calls.first.startedAt);
  }
  if (liveText) return const Live(LiveKind.writing);
  if (run.stalledSince != null) {
    return Live(LiveKind.quiet, since: run.stalledSince);
  }
  if (run.thinking != null) return Live(LiveKind.thinking, since: startedAt);
  if (run.items.any(
    (i) => i is ChildItem && i.kind != 'background' && i.alive,
  )) {
    return Live(LiveKind.child, since: startedAt);
  }
  // A delegated task runs on its own: the turn waits for it only when hostd says so.
  return Live(LiveKind.working, since: startedAt);
}
