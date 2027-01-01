/// The one chat screen: header, thread, what waits for the person, composer. Whose conversation it is (a chat of
/// the computer, an agent in a terminal, a crewmate) is its [ChatSource]'s business.
library;

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/features/crew/crew_text.dart';
import 'package:atlas_mobile/features/crew/run/run_activity.dart'
    show EverySecond;
import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/chat_reader.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/motion_size.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/ui/skeleton.dart';
import 'package:atlas_mobile/features/agents/timeline/chat_messages.dart';
import 'package:atlas_mobile/features/chat/composer.dart';
import 'package:atlas_mobile/features/chat/outbox.dart';
import 'package:atlas_mobile/features/chat/source.dart';
import 'package:atlas_mobile/features/chat/sources/crew.dart';
import 'package:atlas_mobile/features/chat/sources/hostd.dart';
import 'package:atlas_mobile/features/chat/sources/terminal.dart';

class ChatScreen extends ConsumerStatefulWidget {
  const ChatScreen(this.create, {super.key});

  /// A chat of the computer.
  ChatScreen.chat({
    Key? key,
    required MacDevice device,
    required String conversation,
    String? title,
  }) : this(
         () => HostdChatSource(device, conversation, title: title),
         key: key,
       );

  /// An agent in a terminal, or with [sub] one of its subagents.
  ChatScreen.terminal({
    Key? key,
    required MacDevice device,
    required String paneKey,
    required AgentStatus initial,
    required String title,
    String? sub,
  }) : this(
         () => TerminalChatSource(
           device,
           paneKey,
           initial: initial,
           title: title,
           sub: sub,
         ),
         key: key,
       );

  /// A crewmate.
  ChatScreen.crewmate({
    Key? key,
    required MacDevice device,
    required String crewmateId,
    String? scrollToTaskId,
  }) : this(
         () =>
             CrewChatSource(device, crewmateId, scrollToTaskId: scrollToTaskId),
         key: key,
       );

  final ChatSource Function() create;

  @override
  ConsumerState<ChatScreen> createState() => _ChatScreenState();
}

class _ChatScreenState extends ConsumerState<ChatScreen> {
  late final ChatSource _source = widget.create();
  final _text = TextEditingController();
  late final _reader = ChatReader<List<ThreadEntry>>(
    onChanged: () => setState(() {}),
  );
  String? _thread;

  int? _firstHeld;

  @override
  void initState() {
    super.initState();
    _source
      ..start(ref)
      ..addListener(_changed);
    _text.addListener(() => _source.typed(_text.text));
  }

  void _changed() {
    if (mounted) setState(() {});
  }

  @override
  void deactivate() {
    _source.leave();
    super.deactivate();
  }

  @override
  void dispose() {
    _source
      ..removeListener(_changed)
      ..dispose();
    _text.dispose();
    _reader.dispose();
    super.dispose();
  }

  void _send(
    String text,
    List<Attachment> files, {
    required bool dictated,
    required bool readOnly,
  }) {
    HapticFeedback.lightImpact();
    ref
        .read(outboxProvider.notifier)
        .add(
          _source.device,
          _source.prepare(
            Outgoing(
              id: newClientId(),
              to: _source.key,
              text: text,
              files: files,
              dictated: dictated,
              readOnly: readOnly,
              at: DateTime.now().millisecondsSinceEpoch,
            ),
          ),
        );
  }

  /// A message that did not go, back in the field to be written again.
  Future<void> _edit(Outgoing o) async {
    final outbox = ref.read(outboxProvider.notifier);
    final taken = outbox.remove(o.id, keepFiles: true);
    if (taken == null) return;
    final draft = outbox.draft(o.to);
    final text = [taken.text, draft.text].where((t) => t.isNotEmpty).join('\n');
    outbox.saveDraft(
      o.to,
      Draft(text: text, files: [...taken.files, ...draft.files]),
    );
    setState(() => _generation++);
    _text.text = text;
  }

  /// Makes the composer read its draft again.
  int _generation = 0;

  @override
  Widget build(BuildContext context) {
    final model = _source.watch(context, ref);
    final device = _source.device;
    final online = ref.watch(connectionNotifierProvider(device)).value != null;
    final key = _source.key;
    final waiting = [
      for (final o in ref.watch(outboxProvider))
        if (o.to == key) o,
    ];
    if (_thread != model.thread) {
      _thread = model.thread;
      _firstHeld = null;
      _reader.reset();
    }
    // Older messages are what the reader asked for: drawn although they are away from the end.
    final held = _firstHeld;
    if (held != null && model.firstHeld < held) _reader.takeNext();
    _firstHeld = model.firstHeld;
    // What is not at the computer yet is part of the thread: a reader above the end is not moved by it.
    final entries = [
      ..._dated(context, model.entries),
      for (final o in waiting)
        ThreadEntry(
          o.id,
          (context) => _Unsent(
            o,
            computer: device.name,
            refusal: model.refusal,
            onRetry: () => ref.read(outboxProvider.notifier).retry(o.id),
            onEdit: () => _edit(o),
            onDelete: () => ref.read(outboxProvider.notifier).remove(o.id),
          ),
        ),
    ];
    final shown = _reader.view(entries, entries.length);
    final c = AtlasColors.of(context);

    return Listener(
      behavior: HitTestBehavior.translucent,
      onPointerDown: (_) => model.onTouch?.call(),
      child: PopScope(
        canPop: model.canPop,
        onPopInvokedWithResult: (didPop, _) {
          if (!didPop) model.onBack?.call();
        },
        child: Scaffold(
          backgroundColor: c.ground,
          appBar: _header(context, model),
          body: LayoutBuilder(
            builder: (context, body) => Column(
              children: [
                ?model.banner?.call(body.maxHeight),
                Expanded(
                  child: ChatTint(
                    color: model.tint ?? c.accent,
                    child: _threadView(context, model, shown),
                  ),
                ),
                // What waits for an answer: it scrolls inside its share, so the composer never leaves the screen.
                // Arriving or leaving, it grows from the composer's edge instead of shoving the thread in one frame.
                // The bound is outside the animation: when the keyboard takes room, the card never animates
                // down from a height that no longer exists.
                ConstrainedBox(
                  constraints: BoxConstraints(
                    maxHeight: body.maxHeight * (model.asking ? .5 : .25),
                  ),
                  child: MotionSize(
                    duration: Motion.slow,
                    alignment: Alignment.bottomCenter,
                    child: model.footer.isEmpty
                        ? const SizedBox(width: double.infinity)
                        : SingleChildScrollView(
                            reverse: !model.asking,
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.stretch,
                              children: model.footer,
                            ),
                          ),
                  ),
                ),
                if (model.composer.shown)
                  ConstrainedBox(
                    constraints: BoxConstraints(
                      maxHeight: body.maxHeight * model.composer.share,
                    ),
                    child: SingleChildScrollView(
                      reverse: true,
                      child: ChatComposer(
                        key: ValueKey(_generation),
                        controller: _text,
                        spec: model.composer,
                        online: online,
                        chat: key,
                        onSend: _send,
                      ),
                    ),
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  /// Back, who it is with what it is doing under the name, and "...".
  PreferredSizeWidget _header(BuildContext context, ChatModel model) {
    final c = AtlasColors.of(context);
    final theme = Theme.of(context).textTheme;
    final scale = MediaQuery.textScalerOf(context);
    // Grows with the text size instead of clipping the second line.
    final bar = math.max(kToolbarHeight, scale.scale(16 * 1.4 + 12 * 1.4) + 20);
    final below = model.below == null
        ? 0.0
        : math.max(48.0, scale.scale(20) + 16);
    final needs = model.needs;
    final working = needs == null ? model.working : null;
    Widget under(String text, Color color) => Text(
      text,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      style: theme.bodySmall!.copyWith(color: color),
    );
    return AppBar(
      titleSpacing: 0,
      centerTitle: true,
      toolbarHeight: bar,
      bottom: model.below == null
          ? null
          : PreferredSize(
              preferredSize: Size.fromHeight(below),
              child: SizedBox(height: below, child: model.below),
            ),
      title: Semantics(
        button: model.onTitle != null,
        label: model.titleSemantics,
        child: Material(
          color: c.raised,
          shape: const StadiumBorder(),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: model.onTitle,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(
                Space.sm,
                Space.xs,
                Space.lg,
                Space.xs,
              ),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  // A face that works is a live one.
                  if (model.avatar case final face?)
                    Stack(
                      clipBehavior: Clip.none,
                      children: [
                        face,
                        if (working != null || needs != null)
                          Positioned(
                            right: -2,
                            bottom: -2,
                            child: StatusDot(
                              color: needs != null ? c.warning : c.accent,
                              pulse: needs == null,
                              size: 8,
                            ),
                          ),
                      ],
                    ),
                  const SizedBox(width: Space.sm),
                  Flexible(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Text(
                          model.title,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: theme.titleMedium!.copyWith(
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                        if (needs != null)
                          under(needs, c.warning)
                        else if (working != null)
                          EverySecond(
                            builder: (context) =>
                                under(working(context.l10n), c.accent),
                          )
                        else if (model.subtitle case final subtitle?)
                          under(subtitle, c.muted),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
      actions: [
        if (model.menu.isEmpty)
          // The pill stays in the middle.
          const SizedBox(width: kMinInteractiveDimension)
        else
          PopupMenuButton<ChatMenu>(
            tooltip: context.l10n.mobile_chat_menu,
            icon: const Icon(Icons.more_horiz_rounded),
            onSelected: (m) => m.onTap?.call(),
            itemBuilder: (_) => [
              for (final m in model.menu)
                PopupMenuItem(
                  value: m,
                  enabled: m.onTap != null,
                  child: Row(
                    children: [
                      Icon(m.icon, size: 20),
                      const SizedBox(width: Space.md),
                      Flexible(child: Text(m.label)),
                    ],
                  ),
                ),
            ],
          ),
      ],
    );
  }

  /// [entries] with the date written once where each day starts.
  List<ThreadEntry> _dated(BuildContext context, List<ThreadEntry> entries) {
    DateTime? day;
    return [
      for (final e in entries)
        if (e.at case final at? when crewDayOf(at) != day) ...[
          ThreadEntry('day-${day = crewDayOf(at)}', (context) {
            return Text(
              crewDayLabel(context.l10n, at, DateTime.now()),
              textAlign: TextAlign.center,
              style: Theme.of(context).textTheme.labelSmall!
                  .copyWith(color: AtlasColors.of(context).muted),
            );
          }),
          e,
        ] else
          e,
    ];
  }

  Widget _threadView(
    BuildContext context,
    ChatModel model,
    List<ThreadEntry> entries,
  ) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    if (entries.isEmpty) {
      if (model.error case final error?) return error;
      if (model.loading) return const ListSkeleton();
    }
    final older = model.older || model.onOlder != null;
    // Bottom up: the entries, then the way to older ones.
    final count = entries.length + (older ? 1 : 0);
    // A helper of the thread does not outlive a swipe: sideways goes to its neighbour.
    final list = ListView.builder(
      shrinkWrap: model.fromTop,
      reverse: true,
      controller: _reader.scroll,
      physics: const AlwaysScrollableScrollPhysics(),
      padding: const EdgeInsets.all(Space.lg),
      itemCount: count,
      findChildIndexCallback: (key) {
        final value = (key as ValueKey<Object>).value;
        final i = entries.indexWhere((e) => e.key == value);
        return i < 0 ? null : entries.length - 1 - i;
      },
      itemBuilder: (context, i) {
        if (i < entries.length) {
          final e = entries[entries.length - 1 - i];
          return KeyedSubtree(
            key: ValueKey<Object>(e.key),
            child: Padding(
              padding: const EdgeInsets.only(top: Space.md),
              child: Builder(builder: e.build),
            ),
          );
        }
        return Center(
          child: model.onOlder != null
              ? TextButton(
                  onPressed: model.onOlder,
                  child: Text(l.mobile_agents_tab_older),
                )
              : Text(
                  l.mobile_agents_chat_thread_list_older_messages_not_shown,
                  style: Theme.of(context).textTheme.labelSmall!
                      .copyWith(color: c.muted),
                ),
        );
      },
    );
    // Nearing the oldest message held reads the ones before it. They arrive beyond the far end of the reversed
    // list, so nothing on screen moves.
    Widget body = GestureDetector(
      behavior: HitTestBehavior.translucent,
      onHorizontalDragEnd: model.onSwipe == null
          ? null
          : (d) => model.onSwipe!(d.primaryVelocity ?? 0),
      child: Align(
        alignment: model.fromTop ? Alignment.topCenter : Alignment.bottomCenter,
        child: NotificationListener<ScrollUpdateNotification>(
          onNotification: (n) {
            if (n.metrics.extentAfter < 200) model.onOlder?.call();
            return false;
          },
          child: list,
        ),
      ),
    );
    if (model.onRefresh != null) {
      body = RefreshIndicator(
        color: c.accent,
        onRefresh: model.onRefresh!,
        child: body,
      );
    }
    return Stack(
      children: [
        body,
        if (entries.isEmpty) ?model.empty,
        if (_reader.away)
          Positioned(
            bottom: Space.md,
            left: 0,
            right: 0,
            child: Center(
              child: _reader.hasNew
                  ? NewActivityButton(onPressed: _reader.jumpToEnd)
                  : IconButton.filledTonal(
                      tooltip: l.mobile_chat_to_end,
                      icon: const Icon(Icons.arrow_downward_rounded),
                      onPressed: _reader.jumpToEnd,
                    ),
            ),
          ),
      ],
    );
  }
}

/// A message the computer does not have yet: going, waiting for the computer, or refused.
class _Unsent extends StatelessWidget {
  const _Unsent(
    this.message, {
    required this.computer,
    required this.onRetry,
    required this.onEdit,
    required this.onDelete,
    this.refusal,
  });
  final Outgoing message;
  final String computer;
  final Object? Function(HostRefusal)? refusal;
  final VoidCallback onRetry;
  final VoidCallback onEdit;
  final VoidCallback onDelete;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final small = Theme.of(context).textTheme.bodySmall!;
    final failed = message.state == SendState.failed;
    final files = message.files.map((f) => f.name).join(', ');
    return Column(
      crossAxisAlignment: CrossAxisAlignment.end,
      children: [
        if (message.text.isNotEmpty) UserBubble(message.text),
        if (files.isNotEmpty)
          Text(
            files,
            textAlign: TextAlign.end,
            style: small.copyWith(color: c.muted),
          ),
        const SizedBox(height: Space.xs),
        if (!failed && message.progress != null)
          Padding(
            padding: const EdgeInsets.only(bottom: Space.xs),
            child: SizedBox(
              width: 140,
              child: LinearProgressIndicator(value: message.progress),
            ),
          ),
        if (!failed)
          Text(
            message.state == SendState.waiting
                ? l.mobile_chat_send_waiting(computer)
                : l.mobile_chat_send_sending,
            textAlign: TextAlign.end,
            style: small.copyWith(color: c.muted),
          )
        else if (message.refusal case final r?) ...[
          ProblemLine(
            refusal?.call(r) ?? r,
            computer: computer,
            style: small.copyWith(color: c.error),
          ),
        ],
        if (failed || message.state == SendState.waiting)
          Wrap(
            alignment: WrapAlignment.end,
            spacing: Space.sm,
            children: [
              if (failed)
                TextButton(
                  onPressed: onRetry,
                  child: Text(l.mobile_crew_run_retry),
                ),
              TextButton(onPressed: onEdit, child: Text(l.common_action_edit)),
              TextButton(
                onPressed: onDelete,
                child: Text(l.common_action_delete),
              ),
            ],
          ),
      ],
    );
  }
}
