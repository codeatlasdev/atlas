import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/features/crew/command_id.dart';
import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/agent_history.dart';
import 'package:atlas_mobile/core/protocol/agent_tree.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/protocol/timeline_blocks.dart';
import 'package:atlas_mobile/core/protocol/timeline_items.dart';
import 'package:atlas_mobile/core/ui/agent_logo.dart';
import 'package:atlas_mobile/core/ui/chat_reader.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/route_page.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/agents/agent_hub_screen.dart';
import 'package:atlas_mobile/features/agents/agent_info.dart';
import 'package:atlas_mobile/features/agents/agent_switcher.dart';
import 'package:atlas_mobile/features/agents/agents_provider.dart';
import 'package:atlas_mobile/features/agents/chat/ask_dialog.dart';
import 'package:atlas_mobile/features/agents/chat/chat_app_bar.dart';
import 'package:atlas_mobile/features/agents/chat/chat_buzzer.dart';
import 'package:atlas_mobile/features/agents/chat/chat_composer.dart';
import 'package:atlas_mobile/features/agents/chat/chat_strips.dart';
import 'package:atlas_mobile/features/agents/chat/command_sheet.dart';
import 'package:atlas_mobile/features/agents/chat/open_agent_terminal.dart';
import 'package:atlas_mobile/features/agents/chat/pending_zone.dart';
import 'package:atlas_mobile/features/agents/chat/assignment_card.dart';
import 'package:atlas_mobile/features/agents/chat/stale_line.dart';
import 'package:atlas_mobile/features/agents/chat/thread_skeleton.dart';
import 'package:atlas_mobile/features/agents/session_feed.dart';
import 'package:atlas_mobile/features/agents/answer_approval.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';
import 'package:atlas_mobile/features/agents/chat/thread_blocks.dart';
import 'package:atlas_mobile/features/agents/chat/thread_list.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';

/// One agent: its conversation as a timeline (read from its session file, kept up to date while it
/// works), what it is doing now, the pending permission prompt, a box to send the next prompt, a
/// Stop button while it works, and a button to its terminal.
///
/// Its subagents come from `agent_tree`. Focusing one switches the timeline to its own transcript
/// (`agent_history` with `sub`), never anything of its parent's; only the main agent has a composer.
class AgentChatScreen extends ConsumerStatefulWidget {
  const AgentChatScreen({
    super.key,
    required this.device,
    required this.paneKey,
    required this.initial,
    required this.title,
    this.sub,
  });

  final MacDevice device;
  final String paneKey;

  /// Status from the project screen, shown until the live one arrives.
  final AgentStatus initial;
  final String title;

  /// A subagent's dotted name to open focused on (its transcript, read-only).
  final String? sub;

  @override
  ConsumerState<AgentChatScreen> createState() => _AgentChatScreenState();
}

class _AgentChatScreenState extends ConsumerState<AgentChatScreen> {
  final _msg = TextEditingController();
  final _composerFocus = FocusNode();

  /// Where the reader is above the end of the thread, and the thread as they left it.
  late final _reader = ChatReader<ChatThread>(onChanged: () => setState(() {}));
  bool _sending = false;
  bool _stopping = false;
  Object? _error;

  final _thread = ThreadBlocks();
  final _buzzer = ChatBuzzer();

  /// The transcript of each agent looked at, so going back to one draws it at once.
  final _feeds = <String, SessionFeed>{};
  late final SessionFeed _crew = SessionFeed(
    mux: _link,
    command: 'agent_tree',
    pane: widget.paneKey,
  )..addListener(_onCrew);
  String? _statusKey;

  /// The focused feed parsed, and what it was parsed from.
  AgentHistory _history = const AgentHistory();
  (String, int)? _parsed;
  bool _toolRunning = false;

  /// Where the thread on screen is anchored, decided by the first thing shown of this conversation: one
  /// that opened on the hooks' last answer stays at the end, so that answer does not jump when the
  /// history arrives above it; every other starts under the header (a prompt alone too: what arrives
  /// goes under it).
  (String, bool)? _anchor;

  /// The first item held of each conversation at the last build: lower now means older ones arrived.
  final _heldStart = <String, int>{};

  /// A subagent's blocks without its first message, and the blocks they were cut from.
  (List<TimelineBlock>, List<TimelineBlock>)? _withoutTask;

  /// The crew, refreshed by [_crew]; the map screen listens to it.
  final _tree = ValueNotifier<AgentTree>(AgentTree.empty);

  /// Which agent the timeline shows: `''` is the main one, else a dotted subagent id.
  late String _focus = widget.sub ?? '';

  String? get _sub => _focus.isEmpty ? null : _focus;

  /// Terminal and approvals belong to the main agent's pane; a subagent has neither.
  bool get _readOnly => _sub != null;

  @override
  void initState() {
    super.initState();
    // The crew moves the strips and the hub button; a read that brought the same crew never fires this.
    _tree.addListener(_onChanged);
  }

  void _onChanged() {
    if (mounted) setState(() {});
  }

  Multiplexer? _link() => mounted ? liveMux(ref, widget.device) : null;

  SessionFeed get _feed => _feeds[_focus] ??= SessionFeed(
    mux: _link,
    command: 'agent_history',
    pane: widget.paneKey,
    sub: _sub,
    limit: 200,
  )..addListener(_onChanged);

  void _onCrew() {
    final data = _crew.data;
    if (data != null) {
      final t = AgentTree.fromJson(data);
      _buzzer.onTree(t);
      _tree.value = t;
    }
    // A failure changes the line about staleness, not the tree.
    _onChanged();
  }

  Future<void> _reload() => Future.wait([_feed.refresh(), _crew.refresh()]);

  /// Moves the timeline to [id] (`''` = the main agent).
  void _focusNode(String id) {
    if (id == _focus) return;
    HapticFeedback.selectionClick();
    _feeds[_focus]?.setActive(false);
    setState(() {
      _focus = id;
      _reader.reset();
      _error = null;
    });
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

  @override
  void dispose() {
    for (final feed in _feeds.values) {
      feed.dispose();
    }
    _crew.dispose();
    _tree.removeListener(_onChanged);
    _tree.dispose();
    _msg.dispose();
    _composerFocus.dispose();
    _reader.dispose();
    super.dispose();
  }

  /// The newest status for this pane, kept by [build] for the handlers.
  AgentStatus? _status;

  /// What goes to the main agent for [text] typed on the focused agent: its own text on
  /// the main agent, else a line that names the subagent (hostd only reaches the main
  /// agent's terminal, and omp relays it).
  String _outgoing(String text) => _sub == null
      ? text
      : context.l10n.mobile_agents_agent_chat_screen_tell(_sub!, text);

  Future<bool> _sendText(String text) async {
    // Once: a link that is coming back keeps this waiting, and a second tap must not queue a second send.
    if (text.isEmpty || _sending) return false;
    setState(() {
      _sending = true;
      _error = null;
    });
    final Multiplexer mux;
    try {
      mux = await requireMuxOf(ref, widget.device);
    } on DeviceUnavailable catch (e) {
      // Not sent: the composer keeps the draft, and the screen says why.
      if (mounted) {
        setState(() {
          _sending = false;
          _error = e.message;
        });
      }
      return false;
    }
    if (!mounted) return false;
    final steer = _status != null && canSteer(_status!);
    final outgoing = _outgoing(text);
    // A send whose reply was lost with the link is given back; sent again with the same id, hostd types it once.
    final resp = await withCommandId(
      'send:${widget.paneKey}:$outgoing',
      (commandId) => mux.call('agent_send', {
        'pane': widget.paneKey,
        'text': outgoing,
        if (steer) 'steer': true,
        'command_id': commandId,
      }),
    );
    if (!mounted) return false;
    final ok = resp['ok'] == true;
    setState(() {
      _sending = false;
      if (!ok) _error = HostRefusal.fromReply(resp, computer: true);
    });
    if (ok) {
      HapticFeedback.lightImpact();
      _feed.refresh();
    }
    return ok;
  }

  Future<void> _send() async {
    if (await _sendText(_msg.text.trim())) _msg.clear();
  }

  Future<void> _stop() async {
    if (_stopping) return;
    HapticFeedback.mediumImpact();
    setState(() {
      _stopping = true;
      _error = null;
    });
    final Multiplexer mux;
    try {
      mux = await requireMuxOf(ref, widget.device);
    } on DeviceUnavailable catch (e) {
      if (mounted) {
        setState(() {
          _stopping = false;
          _error = e.message;
        });
      }
      return;
    }
    final resp = await mux.call('agent_interrupt', {'pane': widget.paneKey});
    if (!mounted) return;
    setState(() {
      _stopping = false;
      if (resp['ok'] != true) {
        _error = HostRefusal.fromReply(resp, computer: true);
      }
    });
  }

  Future<void> _command() async {
    final pick = await showOmpCommands(context);
    if (pick == null || !mounted) return;
    final (cmd, needsText) = pick;
    if (!needsText) {
      await _sendText(cmd);
      return;
    }
    final text = await askText(
      context,
      context.l10n.mobile_agents_agent_chat_screen_goal,
    );
    if (text == null || text.isEmpty) return;
    await _sendText('$cmd $text');
  }

  void _openHub(AgentStatus status) => pushScreen<void>(
    context,
    AgentHubScreen(
      tree: _tree,
      focus: _focus,
      fallbackAgent: status.agent,
      onFocus: _focusNode,
      onMessage: status.agent == 'omp' ? _messageAbout : null,
    ),
  );

  /// Focuses [n] and puts the cursor in the composer: on the main agent that is a message
  /// to it, on a subagent one to the main agent about it.
  void _messageAbout(AgentNode n) {
    _focusNode(n.id);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _composerFocus.requestFocus();
    });
  }

  Future<void> _switch(Map<String, AgentStatus> all) async {
    final pane = await showAgentSwitcher(
      context,
      agents: all,
      current: widget.paneKey,
    );
    if (pane == null || pane == widget.paneKey || !mounted) return;
    Navigator.of(context).pushReplacement(
      screenRoute<void>(
        context,
        (_) => AgentChatScreen(
          device: widget.device,
          paneKey: pane,
          initial: all[pane]!,
          title: agentTitle(context.l10n, all[pane]!),
        ),
      ),
    );
  }

  /// Reads again on a new link and on a push about the session on screen.
  void _listen() {
    ref.listen(connectionNotifierProvider(widget.device), (prev, next) {
      if (next.value != null && !identical(prev?.value, next.value)) _reload();
    });
    ref.listen(devicePushEventsProvider(widget.device), (_, next) {
      final e = next.value;
      if (e?['ev'] != 'agent_session' || e?['pane'] != widget.paneKey) return;
      if ((e?['sub'] ?? '') == _focus) _feed.refresh();
      _crew.refresh();
    });
  }

  /// A new state (turn started or ended) may mean new turns in the session file.
  void _follow(AgentStatus status) {
    _status = status;
    final key = '${status.state}:${status.updatedAt}';
    if (key == _statusKey) return;
    _statusKey = key;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _reload();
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
      if (!mounted) return;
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
    var blocks = _thread.blocks(
      _history,
      recapLast: turnOver || _sub != null && !(focusNode?.running ?? false),
      lastDuration: _sub == null && status.stateStartedAt > 0 && turnOver
          ? Duration(
              milliseconds: (status.updatedAt - status.stateStartedAt).clamp(
                0,
                1 << 40,
              ),
            )
          : null,
    );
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
    return agentLabel(context.l10n, status.agent);
  }

  PreferredSizeWidget _appBar(
    AgentStatus status,
    Map<String, AgentStatus> all,
  ) => agentChatAppBar(
    context,
    status: status,
    history: _history,
    sub: _sub,
    parent: _sub == null ? null : _parentTitle(status),
    onSwitch: _sub == null && all.length > 1 ? () => _switch(all) : null,
    onHub: _tree.value.subs.isEmpty ? null : () => _openHub(status),
    onTerminal: _readOnly
        ? null
        : () => openAgentTerminal(
            context,
            ref,
            device: widget.device,
            paneKey: widget.paneKey,
            title: widget.title,
          ),
  );

  /// How old what is on screen is, when it is not fresh.
  Widget? _notice(SessionFeed feed, HostRefusal? failure, bool unread) {
    final connection = ref.watch(connectionNotifierProvider(widget.device));
    // Said after two seconds without an answer, not for every rebuild of the link.
    if (ref.watch(linkStalledProvider(widget.device)) ||
        (!connection.isLoading && connection.value == null)) {
      return StaleLine(
        context.l10n.mobile_agents_tab_reconnecting(widget.device.name),
      );
    }
    if (failure != null && !unread) {
      return StaleLine(
        context.l10n.mobile_agents_tab_not_updated,
        onRetry: _reload,
      );
    }
    return feed.reading
        ? StaleLine(context.l10n.mobile_agents_tab_reading)
        : null;
  }

  /// The thread, or the shape of it while it is on the way, or why it cannot be read.
  Widget _timeline(
    SessionFeed feed,
    AgentStatus status,
    List<TimelineBlock> shown,
    String? assignment,
    HostRefusal? failure,
    bool unread,
  ) {
    if (unread && failure != null) {
      return ProblemView(
        problem: Problem.of(
          context.l10n,
          failure,
          doing: context.l10n.mobile_agents_tab_doing_read,
          computer: widget.device.name,
        ),
        onRetry: _reload,
      );
    }
    if (unread) return const ThreadSkeleton();
    // Older messages are what the reader asked for: drawn although they are away from the end.
    final held = _heldStart[_focus];
    if (held != null && feed.start < held) _reader.takeNext();
    _heldStart[_focus] = feed.start;
    // What the list draws: the thread as the reader left it while they are away from the end.
    final view = _reader.view(
      ChatThread(shown, _history.truncated || feed.start > 0),
      shown.length,
    );
    if (_anchor?.$1 != _focus && (shown.isNotEmpty || assignment != null)) {
      final answerFirst =
          feed.data == null &&
          shown.lastOrNull is ItemBlock &&
          (shown.last as ItemBlock).item is AssistantItem;
      _anchor = (_focus, !answerFirst);
    }
    return ThreadList(
      fromTop: _anchor?.$2 ?? true,
      reader: _reader,
      view: view,
      empty: shown.isEmpty && assignment == null,
      header: assignment == null || assignment.isEmpty
          ? null
          : AssignmentCard(assignment, key: ValueKey('assignment-$_focus')),
      onLoadOlder: feed.canLoadOlder ? feed.loadOlder : null,
      blockAt: (i) => _thread.widgetAt(
        view.blocks,
        i,
        _tree.value.node(_focus)?.parent,
        history: _history,
        onOpenSubagent: _focusNode,
      ),
      onRefresh: _reload,
      onSwipe: _swipe,
    );
  }

  Widget _composer(AgentStatus status) => ChatComposer(
    status: status,
    sub: _sub,
    controller: _msg,
    focusNode: _composerFocus,
    sending: _sending,
    stopping: _stopping,
    onSend: _send,
    onStop: _stop,
    onCommand: _command,
  );

  @override
  Widget build(BuildContext context) {
    _listen();
    final all =
        ref.watch(agentStatusMapNotifierProvider(widget.device)).value ??
        const <String, AgentStatus>{};
    final status = all[widget.paneKey] ?? widget.initial;
    _follow(status);
    final feed = _feed;
    _parse(feed);
    _syncPolling(feed, status);
    // Buzz when the main agent itself ends a turn or needs the user.
    _buzzer.onStatus(status);

    final approval = _readOnly
        ? null
        : ref.watch(
            pendingApprovalNotifierProvider((widget.device, widget.paneKey)),
          );
    final (shown, assignment) = _threadOf(feed, status);
    // An older hostd has no `agent_tree`: the chat works without the crew.
    final treeError = _crew.error?.text.contains('unknown variant') ?? false
        ? null
        : _crew.error;
    final failure = feed.error ?? treeError;
    // Nothing of this conversation to show, also while the computer is still on its first read.
    final unread =
        shown.isEmpty &&
        (feed.data == null || feed.reading && _history.items.isEmpty);

    return PopScope(
      // Back from a subagent focused here goes to its parent first.
      canPop: _focus == (widget.sub ?? ''),
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) _focusNode(_parentOfFocus);
      },
      child: Scaffold(
        appBar: _appBar(status, all),
        body: LayoutBuilder(
          builder: (context, body) => Column(
            children: [
              ChatStrips(
                bodyHeight: body.maxHeight,
                treeNotifier: _tree,
                focus: _focus,
                status: status,
                onFocus: _focusNode,
                onHub: () => _openHub(status),
                onMessage: status.agent == 'omp' ? _messageAbout : null,
                notice: _notice(feed, failure, unread),
              ),
              Expanded(
                child: _timeline(
                  feed,
                  status,
                  shown,
                  assignment,
                  failure,
                  unread,
                ),
              ),
              PendingZone(
                approval: approval,
                error: _error,
                computer: widget.device.name,
                maxHeight: body.maxHeight * .25,
                onAnswer: (a, allow) =>
                    answerAgentApproval(context, ref, widget.device, a, allow),
                loadInput: (pane, req) =>
                    loadApprovalInput(ref, widget.device, pane, req),
              ),
              // Rigid when there is room, scrolls when there is not (large text with the
              // keyboard up on a short phone): the field is always reachable.
              ConstrainedBox(
                constraints: BoxConstraints(maxHeight: body.maxHeight * .5),
                child: SingleChildScrollView(
                  reverse: true,
                  child: _composer(status),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
