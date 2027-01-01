part of 'terminal.dart';

/// What the conversation is drawn with.
extension _TerminalView on TerminalChatSource {
  Widget? _notice(
    WidgetRef ref,
    AppLocalizations l,
    Object? failure, {
    required bool unread,
  }) {
    final feed = _feed;
    final connection = ref.watch(connectionNotifierProvider(device));
    // How old what is on screen is. Said after two seconds without an answer, not for every rebuild of the link.
    return ref.watch(computerAwayProvider(device))
        ? StaleLine(l.mobile_chat_away_banner(device.name))
        : connection.value == null && !connection.isLoading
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
          TerminalChatSource._keyOf(b, seen),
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
    HostInfo? host, {
    required bool elsewhere,
  }) {
    final subName = _sub?.split('.').last;
    final steer = canSteer(status);
    final canType = canSendChat(status) || steer;
    final working = status.state == 'working';
    // Only omp relays a line addressed to one of its subagents.
    final relays = _sub == null || status.agent == 'omp';
    final canAct = host?.canAct ?? true;
    return ComposerSpec(
      enabled: canType && canAct,
      maxFiles: host?.limits.files ?? const HostLimits().files,
      maxFileBytes: host?.limits.fileBytes ?? const HostLimits().fileBytes,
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
      shown: relays && !status.ended,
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
          : elsewhere
          ? l.mobile_chat_terminal_hint
          : switch (status.state) {
              'working' =>
                l.mobile_agents_chat_chat_composer_working_tap_stop_interrupt,
              'blocked' =>
                l.mobile_agents_chat_chat_composer_answer_request_above_first,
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

  /// The session goes on in a chat of the computer, where the computer can do that.
  Future<void> _resume(AgentStatus status) async {
    _error = null;
    try {
      final mux = await requireMuxOf(_ref, device);
      final reply = await mux.call('chat_open', {
        'agent': status.agent,
        'session_id': status.sessionId,
      });
      if (reply['ok'] != true) {
        _error = HostRefusal.fromReply(reply, computer: true);
      } else if (!_disposed && _context.mounted) {
        final conversation = (reply['data'] as Map)['conversation'] as String;
        unawaited(
          Navigator.of(_context).pushReplacement(
            screenRoute<void>(
              _context,
              (_) =>
                  ChatScreen.chat(device: device, conversation: conversation),
            ),
          ),
        );
        return;
      }
    } on DeviceUnavailable catch (e) {
      _error = e.message;
    }
    _changed();
  }

  List<Widget> _footer(
    BuildContext context,
    WidgetRef ref,
    AppLocalizations l,
    AgentStatus status,
    AgentApproval? approval, {
    required HostInfo? host,
    required bool canApprove,
    required bool elsewhere,
  }) {
    final resumes =
        (host?.hasOneAgent ?? false) &&
        status.sessionId != null &&
        (builtinAgentOf(status.agent)?.chats ?? false);
    return [
      if (status.ended && !_readOnly)
        EndedCard(
          onResume: resumes ? () => _resume(status) : null,
          onNew: () => startAgent(context, [device]),
        ),
      if (elsewhere)
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: Space.lg),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(
                l.mobile_chat_terminal_asks,
                style: Theme.of(context).textTheme.bodySmall!
                    .copyWith(color: AtlasColors.of(context).muted),
              ),
              const SizedBox(height: Space.xs),
              FilledButton.icon(
                icon: const Icon(Icons.terminal, size: 18),
                label: Text(l.mobile_chat_open_terminal),
                onPressed: () => openAgentTerminal(
                  context,
                  ref,
                  device: device,
                  paneKey: paneKey,
                  title: title,
                ),
              ),
            ],
          ),
        ),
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

  String? _subtitle(
    AppLocalizations l,
    AgentStatus status,
    NowAct act, {
    required bool away,
  }) => status.ended
      ? l.mobile_chat_list_ended
      : away && act.running
      ? l.mobile_chat_last_seen_working
      : _sub != null
      ? l.mobile_agents_tab_subagent_of(_parentTitle(status))
      : act.tone == NowTone.failed
      ? act.text
      : null;

  String Function(AppLocalizations)? _working(
    AgentStatus status,
    NowAct act, {
    required bool away,
  }) => act.running && !away && !status.ended
      ? (l) =>
            act.sinceMs > 0 ? '${act.text} · ${elapsed(act.sinceMs)}' : act.text
      : null;

  Widget? _unreadProblem(AppLocalizations l, Object? failure) => failure == null
      ? null
      : ProblemView(
          problem: Problem.of(
            l,
            failure,
            doing: l.mobile_agents_tab_doing_read,
            computer: device.name,
          ),
          onRetry: _reload,
        );
}
