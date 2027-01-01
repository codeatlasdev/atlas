/// An agent in a terminal: its conversation is read from its session file (`agent_history`), its subagents from
/// `agent_tree`, and it is written to through its terminal (`agent_send`). Focusing a subagent shows its own
/// transcript, never anything of its parent's.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/protocol/agent_approval.dart';
import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/agent_history.dart';
import 'package:atlas_mobile/core/protocol/agent_tree.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/protocol/timeline_blocks.dart';
import 'package:atlas_mobile/core/protocol/timeline_items.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';
import 'package:atlas_mobile/core/ui/agent_logo.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/ui/route_page.dart';
import 'package:atlas_mobile/core/ui/skeleton.dart';
import 'package:atlas_mobile/features/agents/timeline/chat_messages.dart';
import 'package:atlas_mobile/features/agents/agent_hub_screen.dart';
import 'package:atlas_mobile/features/agents/agent_info.dart';
import 'package:atlas_mobile/features/agents/agent_switcher.dart';
import 'package:atlas_mobile/features/agents/agents_provider.dart';
import 'package:atlas_mobile/features/agents/answer_approval.dart';
import 'package:atlas_mobile/features/agents/approval_banner.dart';
import 'package:atlas_mobile/features/agents/chat/assignment_card.dart';
import 'package:atlas_mobile/features/agents/chat/chat_buzzer.dart';
import 'package:atlas_mobile/features/agents/chat/chat_strips.dart';
import 'package:atlas_mobile/features/agents/chat/command_sheet.dart';
import 'package:atlas_mobile/features/agents/chat/open_agent_terminal.dart';
import 'package:atlas_mobile/features/agents/chat/stale_line.dart';
import 'package:atlas_mobile/features/agents/chat/ask_dialog.dart';
import 'package:atlas_mobile/features/agents/session_feed.dart';
import 'package:atlas_mobile/features/agents/timeline/timeline_block.dart';
import 'package:atlas_mobile/features/chat/chat_screen.dart';
import 'package:atlas_mobile/features/chat/outbox.dart';
import 'package:atlas_mobile/features/agents/now.dart';
import 'package:atlas_mobile/features/agents/hub/agent_detail.dart';
import 'package:atlas_mobile/features/chat/source.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart'
    show loadApprovalInput;

/// omp queues a typed message as steering while it works; nothing else takes one.
bool canSteer(AgentStatus s) => s.agent == 'omp' && s.state == 'working';

class TerminalChatSource extends ChatSource {
  TerminalChatSource(
    this.device,
    this.paneKey, {
    required this.initial,
    required this.title,
    this.sub,
  }) : _focus = sub ?? '';

  @override
  final MacDevice device;
  final String paneKey;

  /// Status from the screen that opened this, shown until the live one arrives.
  final AgentStatus initial;
  final String title;

  /// A subagent's dotted name to open focused on.
  final String? sub;

  late WidgetRef _ref;
  late BuildContext _context;
  final _composerFocus = FocusNode();
  bool _stopping = false;
  Object? _error;
  bool _disposed = false;

  final _buzzer = ChatBuzzer();

  /// The transcript of each agent looked at, so going back to one draws it at once.
  final _feeds = <String, SessionFeed>{};
  late final SessionFeed _crew = SessionFeed(
    mux: _link,
    command: 'agent_tree',
    pane: paneKey,
  )..addListener(_onCrew);
  String? _statusKey;

  /// The focused feed parsed, and what it was parsed from.
  AgentHistory _history = const AgentHistory();
  (String, int)? _parsed;
  bool _toolRunning = false;

  /// Where the thread on screen is anchored, decided by the first thing shown of this conversation: one that
  /// opened on the hooks' last answer stays at the end, so that answer does not jump when the history arrives
  /// above it; every other starts under the header.
  (String, bool)? _anchor;

  List<TimelineBlock>? _grouped;
  (AgentHistory, bool, Duration?)? _groupedOf;

  /// The widget built for each block of [_grouped], so a rebuild for another reason skips them.
  final _built = <TimelineBlock, Widget>{};
  String? _builtParent;

  /// A subagent's blocks without its first message, and the blocks they were cut from.
  (List<TimelineBlock>, List<TimelineBlock>)? _withoutTask;

  /// The crew, refreshed by [_crew]; the map screen listens to it.
  final _tree = ValueNotifier<AgentTree>(AgentTree.empty);

  /// Which agent the timeline shows: `''` is the main one, else a dotted subagent id.
  String _focus;

  String? get _sub => _focus.isEmpty ? null : _focus;

  /// Terminal and approvals belong to the main agent's pane; a subagent has neither.
  bool get _readOnly => _sub != null;

  @override
  ChatKey get key =>
      (kind: TargetKind.terminal, node: device.nodeId, id: paneKey);

  @override
  void start(WidgetRef ref) {
    _ref = ref;
    // The crew moves the strips and the hub button; a read that brought the same crew never fires this.
    _tree.addListener(_changed);
  }

  void _changed() {
    if (!_disposed) notifyListeners();
  }

  @override
  void dispose() {
    _disposed = true;
    for (final feed in _feeds.values) {
      feed.dispose();
    }
    _crew.dispose();
    _tree.removeListener(_changed);
    _tree.dispose();
    _composerFocus.dispose();
    super.dispose();
  }

  Multiplexer? _link() => _disposed ? null : liveMux(_ref, device);

  SessionFeed get _feed => _feeds[_focus] ??= SessionFeed(
    mux: _link,
    command: 'agent_history',
    pane: paneKey,
    sub: _sub,
    limit: 200,
  )..addListener(_changed);

  void _onCrew() {
    final data = _crew.data;
    if (data != null) {
      final t = AgentTree.fromJson(data);
      _buzzer.onTree(t);
      _tree.value = t;
    }
    // A failure changes the line about staleness, not the tree.
    _changed();
  }

  Future<void> _reload() => Future.wait([_feed.refresh(), _crew.refresh()]);

  /// Moves the timeline to [id] (`''` = the main agent).
  void _focusNode(String id) {
    if (id == _focus) return;
    HapticFeedback.selectionClick();
    _feeds[_focus]?.setActive(false);
    _focus = id;
    _error = null;
    _changed();
    _feed.refresh();
  }

  /// One step up from a subagent: its parent, listed by the tree or read from its dotted id.
  String get _parentOfFocus {
    final dot = _focus.lastIndexOf('.');
    return _tree.value.node(_focus)?.parent ??
        (dot < 0 ? '' : _focus.substring(0, dot));
  }

  /// Swipe on the timeline: to the next or previous sibling of the focused agent.
  void _swipe(double velocity) {
    if (velocity.abs() < 300) return;
    final sibs = _tree.value.siblings(_focus);
    final at = sibs.indexWhere((n) => n.id == _focus);
    if (sibs.length < 2 || at < 0) return;
    final to = at + (velocity < 0 ? 1 : -1);
    if (to < 0 || to >= sibs.length) return;
    _focusNode(sibs[to].id);
  }

  /// The newest status for this pane, for the handlers.
  AgentStatus? _status;

  /// What goes to the main agent for words typed on the focused agent: its own on the main agent, else a line that
  /// names the subagent (hostd only reaches the main agent's terminal, and omp relays it).
  @override
  Outgoing prepare(Outgoing message) => Outgoing(
    id: message.id,
    to: message.to,
    files: message.files,
    text: _sub == null
        ? message.text
        : _context.l10n.mobile_agents_agent_chat_screen_tell(
            _sub!,
            message.text,
          ),
    steer: _status != null && canSteer(_status!),
    at: message.at,
  );

  Future<void> _stop() async {
    if (_stopping) return;
    HapticFeedback.mediumImpact();
    _stopping = true;
    _error = null;
    _changed();
    try {
      final mux = await requireMuxOf(_ref, device);
      final resp = await mux.call('agent_interrupt', {'pane': paneKey});
      if (resp['ok'] != true) {
        _error = HostRefusal.fromReply(resp, computer: true);
      }
    } on DeviceUnavailable catch (e) {
      _error = e.message;
    }
    _stopping = false;
    _changed();
  }

  Future<void> _say(String text) => _ref
      .read(outboxProvider.notifier)
      .add(device, prepare(Outgoing(id: newClientId(), to: key, text: text)));

  Future<void> _command() async {
    final context = _context;
    final pick = await showOmpCommands(context);
    if (pick == null || _disposed || !context.mounted) return;
    final (cmd, needsText) = pick;
    if (!needsText) return _say(cmd);
    final text = await askText(
      context,
      context.l10n.mobile_agents_agent_chat_screen_goal,
    );
    if (text == null || text.isEmpty || _disposed) return;
    await _say('$cmd $text');
  }

  void _openHub(AgentStatus status) => pushScreen<void>(
    _context,
    AgentHubScreen(
      tree: _tree,
      focus: _focus,
      fallbackAgent: status.agent,
      onFocus: _focusNode,
      onMessage: status.agent == 'omp' ? _messageAbout : null,
    ),
  );

  /// Focuses [n] and puts the cursor in the composer.
  void _messageAbout(AgentNode n) {
    _focusNode(n.id);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!_disposed) _composerFocus.requestFocus();
    });
  }

  Future<void> _switch(Map<String, AgentStatus> all) async {
    final context = _context;
    final pane = await showAgentSwitcher(
      context,
      agents: all,
      current: paneKey,
    );
    if (pane == null || pane == paneKey || !context.mounted) return;
    Navigator.of(context).pushReplacement(
      screenRoute<void>(
        context,
        (_) => ChatScreen.terminal(
          device: device,
          paneKey: pane,
          initial: all[pane]!,
          title: agentTitle(context.l10n, all[pane]!),
        ),
      ),
    );
  }

  /// A new state (turn started or ended) may mean new turns in the session file.
  void _follow(AgentStatus status) {
    _status = status;
    final key = '${status.state}:${status.updatedAt}';
    if (key == _statusKey) return;
    _statusKey = key;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!_disposed) _reload();
    });
  }

  /// The focused transcript, parsed once per change.
  void _parse(SessionFeed feed) {
    final at = (_focus, feed.version);
    if (_parsed == at) return;
    _parsed = at;
    final data = feed.data;
    _history = data == null
        ? const AgentHistory()
        : AgentHistory.fromJson(data);
    _toolRunning = _history.items.any(
      (i) => i is ToolItem && i.status == 'running',
    );
  }

  /// A subagent is read while it runs; the agent while it can still add steps.
  void _syncPolling(SessionFeed feed, AgentStatus status) {
    final focusNode = _tree.value.node(_focus);
    final active = _sub != null
        ? (_history.items.isEmpty ||
              agentActive(status.state) ||
              (focusNode?.running ?? false) ||
              _toolRunning)
        : agentActive(status.state);
    final treeActive = agentActive(status.state) || _tree.value.anyRunning;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (_disposed) return;
      feed.setActive(active);
      _crew.setActive(treeActive);
    });
  }

  /// The blocks of the thread and, on a subagent, what it was asked to do.
  (List<TimelineBlock>, String?) _threadOf(
    SessionFeed feed,
    AgentStatus status,
  ) {
    final focusNode = _tree.value.node(_focus);
    final turnOver = !agentActive(status.state);
    final recapLast =
        turnOver || _sub != null && !(focusNode?.running ?? false);
    final lastDuration = _sub == null && status.stateStartedAt > 0 && turnOver
        ? Duration(
            milliseconds: (status.updatedAt - status.stateStartedAt).clamp(
              0,
              1 << 40,
            ),
          )
        : null;
    // Grouped once per history, so the blocks keep their identity.
    final of = (_history, recapLast, lastDuration);
    if (_groupedOf != of) {
      _grouped = foldSteps(
        groupTimeline(
          _history.items,
          recapLast: recapLast,
          lastDuration: lastDuration,
        ),
        running: !recapLast,
        lastDuration: lastDuration,
      );
      _groupedOf = of;
      _built.clear();
    }
    var blocks = _grouped!;
    // A subagent's first message is what it was asked: folded on top, not a wall of text in the thread.
    String? assignment;
    if (_sub != null) {
      if (feed.start == 0) {
        if (blocks.firstOrNull case ItemBlock(item: UserItem(:final text))) {
          assignment = text;
          // Cut once per thread, not on every build.
          if (!identical(_withoutTask?.$1, blocks)) {
            _withoutTask = (blocks, blocks.sublist(1));
          }
          blocks = _withoutTask!.$2;
        }
      }
      assignment ??= focusNode?.task;
    }
    if (blocks.isNotEmpty || _sub != null) return (blocks, assignment);
    // Without session turns yet: what the hooks reported. Those are the main agent's words, never a
    // subagent's.
    return (
      [
        if (status.prompt != null) ItemBlock(UserItem(status.prompt!)),
        if (status.lastMessage != null && status.state != 'working')
          ItemBlock(AssistantItem(status.lastMessage!)),
      ],
      assignment,
    );
  }

  /// What the person knows the parent by: its subagent name, else the main conversation's title (never
  /// a line of its transcript).
  String _parentTitle(AgentStatus status) {
    final parent = _parentOfFocus;
    if (parent.isNotEmpty) return parent.split('.').last;
    for (final title in [
      _feeds['']?.data?['title'] as String?,
      _tree.value.node('')?.name,
      status.title,
    ]) {
      if (title != null && title.trim().isNotEmpty) return title.trim();
    }
    return agentLabel(_context.l10n, status.agent);
  }

  /// The same block after the history is read again has the same key, so what was opened in it stays open.
  static Object _keyOf(TimelineBlock b, Map<Object, int> seen) {
    final what = switch (b) {
      ToolGroup(:final calls) => (ToolGroup, calls.first.id),
      StepsFold(:final calls) => (StepsFold, calls.first.id),
      SubagentsBlock(:final call) => (SubagentsBlock, call.id),
      ItemBlock(item: UserItem(:final text)) => (UserItem, text),
      ItemBlock(item: AssistantItem(:final text)) => (AssistantItem, text),
      ItemBlock(:final item) => item.runtimeType,
      RecapBlock() => RecapBlock,
    };
    return (what, seen.update(what, (n) => n + 1, ifAbsent: () => 0));
  }

  String _chatTitle(AppLocalizations l, AgentStatus status) =>
      _sub?.split('.').last ??
      agentTitle(
        l,
        status,
        historyTitle: _history.title,
        firstPrompt:
            _history.items.whereType<UserItem>().firstOrNull?.text ?? '',
      );

  /// Where the thread is held on its first entries: from the top unless it opens on an answer alone.
  void _noteAnchor(
    SessionFeed feed,
    List<TimelineBlock> blocks, {
    required bool empty,
  }) {
    if (_anchor?.$1 != _focus && !empty) {
      final answerFirst =
          feed.data == null &&
          blocks.lastOrNull is ItemBlock &&
          (blocks.last as ItemBlock).item is AssistantItem;
      _anchor = (_focus, !answerFirst);
    }
  }

  /// An older hostd has no `agent_tree`: the chat works without the crew.
  Object? get _treeError =>
      _crew.error?.text.contains('unknown variant') ?? false
      ? null
      : _crew.error;

  @override
  ChatModel watch(BuildContext context, WidgetRef ref) {
    _ref = ref;
    _context = context;
    final l = context.l10n;
    _listen(ref);
    final all =
        ref.watch(agentStatusMapNotifierProvider(device)).value ??
        const <String, AgentStatus>{};
    final status = all[paneKey] ?? initial;
    _follow(status);
    final feed = _feed;
    _parse(feed);
    _syncPolling(feed, status);
    // Buzz when the main agent itself ends a turn or needs the user.
    _buzzer.onStatus(status);

    final approval = _readOnly
        ? null
        : ref.watch(pendingApprovalNotifierProvider((device, paneKey)));
    final (blocks, assignment) = _threadOf(feed, status);
    final failure = feed.error ?? _treeError;
    // Nothing of this conversation to show, also while the computer is still on its first read.
    final unread =
        blocks.isEmpty &&
        (feed.data == null || feed.reading && _history.items.isEmpty);
    final notice = _notice(ref, l, failure, unread: unread);
    final entries = _entries(blocks, assignment);

    // The one line under the name: what the agent shown does now.
    final node = _focus.isEmpty ? null : _tree.value.node(_focus);
    final act = _focus.isEmpty
        ? mainAct(l, status, _tree.value)
        : node == null
        ? NowAct(l.common_state_loading, NowTone.quiet)
        : subAct(l, node);
    final chatTitle = _chatTitle(l, status);
    final host = ref.watch(hostInfoProvider(device)).value;
    final canApprove = host?.canApprove ?? true;
    final composer = _composerSpec(l, status, host);
    _noteAnchor(feed, blocks, empty: entries.isEmpty);

    return ChatModel(
      thread: _focus,
      composer: composer,
      title: chatTitle,
      subtitle: _sub != null
          ? l.mobile_agents_tab_subagent_of(_parentTitle(status))
          : act.tone == NowTone.failed
          ? act.text
          : null,
      needs: act.tone == NowTone.needsYou ? act.text : null,
      working: act.running
          ? (l) => act.sinceMs > 0
                ? '${act.text} · ${elapsed(act.sinceMs)}'
                : act.text
          : null,
      tint: agentTint(status.agent),
      avatar: AgentLogo(status.agent, size: 30),
      onTitle: _onTitle(context, status, node, all),
      menu: _menu(context, ref, l, status),
      banner: (bodyHeight) => ChatStrips(
        bodyHeight: bodyHeight,
        treeNotifier: _tree,
        focus: _focus,
        onHub: () => _openHub(status),
        notice: notice,
      ),
      entries: entries,
      older: _history.truncated || feed.start > 0,
      firstHeld: feed.start,
      onOlder: feed.canLoadOlder ? feed.loadOlder : null,
      loading: unread,
      error: unread && failure != null
          ? ProblemView(
              problem: Problem.of(
                l,
                failure,
                doing: l.mobile_agents_tab_doing_read,
                computer: device.name,
              ),
              onRetry: _reload,
            )
          : null,
      empty: _empty(
        l,
        unread: unread,
        failed: failure != null,
        nothing: entries.isEmpty,
        canType: canSendChat(status) || canSteer(status),
      ),
      onRefresh: _reload,
      footer: _footer(context, ref, l, approval, canApprove: canApprove),
      // Back from a subagent focused here goes to its parent first.
      canPop: _focus == (sub ?? ''),
      onBack: () => _focusNode(_parentOfFocus),
      onSwipe: _swipe,
      fromTop: _anchor?.$2 ?? true,
    );
  }

  /// Follows the link, what the computer pushes of this pane and what it takes from the outbox.
  void _listen(WidgetRef ref) {
    ref.listen(connectionNotifierProvider(device), (prev, next) {
      if (next.value != null && !identical(prev?.value, next.value)) _reload();
    });
    ref.listen(devicePushEventsProvider(device), (_, next) {
      final e = next.value;
      if (e?['ev'] != 'agent_session' || e?['pane'] != paneKey) return;
      if ((e?['sub'] ?? '') == _focus) _feed.refresh();
      _crew.refresh();
    });
    // A message the computer took: the transcript has it in a moment.
    ref.listen(outboxProvider, (prev, next) {
      final left = (prev ?? const []).where(
        (o) => o.to == key && !next.contains(o),
      );
      if (left.isNotEmpty) _feed.refresh();
    });
  }

  Widget? _notice(
    WidgetRef ref,
    AppLocalizations l,
    Object? failure, {
    required bool unread,
  }) {
    final feed = _feed;
    final connection = ref.watch(connectionNotifierProvider(device));
    // How old what is on screen is. Said after two seconds without an answer, not for every rebuild of the link.
    return ref.watch(linkStalledProvider(device)) ||
            (!connection.isLoading && connection.value == null)
        ? StaleLine(l.mobile_agents_tab_reconnecting(device.name))
        : failure != null && !unread
        ? StaleLine(l.mobile_agents_tab_not_updated, onRetry: _reload)
        : feed.reading
        ? StaleLine(l.mobile_agents_tab_reading)
        : null;
  }

  /// The timeline's blocks as the thread's entries, built once each.
  List<ThreadEntry> _entries(List<TimelineBlock> blocks, String? assignment) {
    final parentId = _tree.value.node(_focus)?.parent;
    if (parentId != _builtParent) {
      _built.clear();
      _builtParent = parentId;
    }
    final seen = <Object, int>{};
    return [
      if (assignment != null && assignment.isNotEmpty)
        ThreadEntry('assignment-$_focus', (_) => AssignmentCard(assignment)),
      for (final b in blocks)
        ThreadEntry(
          _keyOf(b, seen),
          (_) => _built[b] ??= Builder(
            builder: (context) => timelineBlock(
              context,
              b,
              history: _history,
              onOpenSubagent: _focusNode,
              parentId: parentId,
            ),
          ),
        ),
    ];
  }

  ComposerSpec _composerSpec(
    AppLocalizations l,
    AgentStatus status,
    HostInfo? host,
  ) {
    final subName = _sub?.split('.').last;
    final steer = canSteer(status);
    final canType = canSendChat(status) || steer;
    final working = status.state == 'working';
    // Only omp relays a line addressed to one of its subagents.
    final relays = _sub == null || status.agent == 'omp';
    final canAct = host?.canAct ?? true;
    return ComposerSpec(
      enabled: canType && canAct,
      voice: true,
      // A subagent is written to through the main agent's line: words only.
      photos: _sub == null,
      files: _sub == null,
      noAttach: host != null && !host.caps.contains('pane_files')
          ? l.mobile_chat_attach_terminal_text_only(device.name)
          : null,
      chipNote: l.mobile_chat_attach_as_path,
      note: canAct ? null : l.mobile_chat_view_only,
      steer: steer,
      focus: _composerFocus,
      shown: relays,
      hint: _sub != null && canType
          ? (steer
                ? l.mobile_agents_chat_chat_composer_steer_main_about(subName!)
                : l.mobile_agents_chat_chat_composer_message_main_about(
                    subName!,
                  ))
          : steer
          ? l.mobile_agents_chat_chat_composer_steer_agent
          : canType
          ? null
          : switch (status.state) {
              'working' =>
                l.mobile_agents_chat_chat_composer_working_tap_stop_interrupt,
              'blocked' =>
                l.mobile_agents_chat_chat_composer_answer_request_above_first,
              'waiting' =>
                l.mobile_agents_chat_chat_composer_agent_asked_something_its,
              _ => l.mobile_agents_chat_chat_composer_agent_cannot_take_message,
            },
      onCommands:
          canAct && status.agent == 'omp' && _sub == null && canSendChat(status)
          ? _command
          : null,
      onStop: working && canAct ? _stop : null,
      stopping: _stopping,
    );
  }

  Widget? _empty(
    AppLocalizations l, {
    required bool unread,
    required bool failed,
    required bool nothing,
    required bool canType,
  }) {
    return unread && !failed
        ? const ListSkeleton()
        : nothing
        ? canType
              ? const ChatEmpty()
              : EmptyState(
                  title: l.mobile_agents_chat_thread_list_nothing_here_yet,
                  message:
                      l.mobile_agents_chat_thread_list_what_agent_does_shows,
                )
        : null;
  }

  /// A press on the name: the focused agent's detail, else the other agents.
  VoidCallback? _onTitle(
    BuildContext context,
    AgentStatus status,
    AgentNode? node,
    Map<String, AgentStatus> all,
  ) {
    return node != null
        ? () => showAgentDetail(
            context,
            tree: _tree,
            id: node.id,
            fallbackAgent: status.agent,
            onOpen: _focusNode,
            onJump: _focusNode,
            onMessage: status.agent == 'omp' ? _messageAbout : null,
          )
        : _sub == null && all.length > 1
        ? () => _switch(all)
        : null;
  }

  List<ChatMenu> _menu(
    BuildContext context,
    WidgetRef ref,
    AppLocalizations l,
    AgentStatus status,
  ) {
    return [
      ChatMenu(
        Icons.hub_outlined,
        l.mobile_agents_agent_hub_screen_agent_hub,
        _tree.value.subs.isEmpty ? null : () => _openHub(status),
      ),
      if (!_readOnly)
        ChatMenu(
          Icons.terminal,
          l.mobile_app_terminal,
          () => openAgentTerminal(
            context,
            ref,
            device: device,
            paneKey: paneKey,
            title: title,
          ),
        ),
    ];
  }

  List<Widget> _footer(
    BuildContext context,
    WidgetRef ref,
    AppLocalizations l,
    AgentApproval? approval, {
    required bool canApprove,
  }) {
    return [
      if (approval != null && !canApprove)
        Padding(
          padding: const EdgeInsets.all(Space.md),
          child: Text(l.mobile_chat_ask_no_approve),
        )
      else if (approval != null)
        ApprovalBanner(
          approval: approval,
          onAnswer: (allow) =>
              answerAgentApproval(context, ref, device, approval, allow),
          loadInput: (pane, req) => loadApprovalInput(ref, device, pane, req),
        ),
      if (_error != null)
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: Space.md),
          child: ProblemLine(_error!, computer: device.name),
        ),
    ];
  }
}
