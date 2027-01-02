part of 'hostd.dart';

/// What the conversation is drawn with.
extension _HostdView on HostdChatSource {
  List<ChatMenu> _menu(
    AppLocalizations l,
    ChatProfile profile, {
    required bool canAct,
    required HostInfo? host,
  }) {
    return [
      if (_feed.loaded && canAct)
        ChatMenu(
          Icons.person_outline_rounded,
          l.mobile_chat_profile_title,
          () => _profile(profile),
        ),
      if (_feed.loaded && canAct && (host?.caps.contains('crew') ?? false))
        ChatMenu(
          Icons.groups_outlined,
          l.mobile_chat_make_crewmate,
          () => _profile(profile, crewmate: true),
        ),
    ];
  }

  /// Why nothing could be read, with a way to try again.
  Widget? _problem(AppLocalizations l) {
    final feedError = _feed.error;
    return !_feed.loaded && feedError != null
        ? ProblemView(
            problem: Problem.of(
              l,
              feedError,
              doing: l.mobile_agents_tab_doing_read,
              computer: device.name,
            ),
            onRetry: () {
              _feed.error = null;
              unawaited(_feed.load());
            },
          )
        : null;
  }

  /// What is over the box: what waits for the person, the helpers, the queue.
  List<Widget> _footer(
    BuildContext context, {
    required bool canAct,
    required bool canApprove,
    required bool running,
    required ChatCapabilities caps,
  }) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final state = _feed.state;
    final released = _feed.released;
    final helpers = running && caps.tell && canAct && state.turns.isNotEmpty
        ? [
            for (final i in state.turns.last.run.items)
              if (i is ChildItem && i.alive && i.chat == null) i,
          ]
        : const <ChildItem>[];
    return [
      for (final ask in state.asks.values)
        if (ask.question)
          ChatQuestionCard(
            key: ValueKey(ask.id),
            ask: ask,
            chosen: _chosen,
            enabled: canAct,
            onAnswer: (answers) => _answer(ask, {'answers': answers}),
            onCancel: () => _answer(ask, {'cancel': true}),
          )
        else
          ChatApprovalCard(
            key: ValueKey(ask.id),
            ask: ask,
            canApprove: canApprove,
            onAnswer: (allow, {always = false}) =>
                _answer(ask, {'allow': allow, if (always) 'always': true}),
          ),
      for (final child in helpers)
        ListTile(
          dense: true,
          leading: const Icon(Icons.subdirectory_arrow_right_rounded),
          title: Text(child.name),
          trailing: const Icon(Icons.chat_bubble_outline_rounded),
          onTap: () => _tell(child),
        ),
      if (state.queue.paused && canAct)
        Row(
          children: [
            const SizedBox(width: Space.lg),
            Expanded(child: Text(l.mobile_chat_queue_paused)),
            TextButton(
              onPressed: () => _call('chat_queue', {
                'op': {'do': 'resume'},
              }),
              child: Text(l.mobile_chat_queue_resume),
            ),
          ],
        ),
      ..._queued(context, canAct: canAct, running: running, caps: caps),
      if (released)
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: Space.lg),
          child: Row(
            children: [
              Expanded(
                child: Text(
                  l.mobile_chat_released,
                  style: Theme.of(context).textTheme.bodySmall!
                      .copyWith(color: c.muted),
                ),
              ),
              if (canAct)
                TextButton(
                  onPressed: () => _call('chat_open', const {}),
                  child: Text(l.mobile_chat_take_back),
                ),
            ],
          ),
        ),
      if (_error != null)
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: Space.lg),
          child: ProblemLine(_error!, computer: device.name),
        ),
    ];
  }

  /// The messages waiting their turn.
  List<Widget> _queued(
    BuildContext context, {
    required bool canAct,
    required bool running,
    required ChatCapabilities caps,
  }) {
    final l = context.l10n;
    final queue = _feed.state.queue.items;
    return [
      for (var i = 0; i < queue.length; i++)
        QueueCard(
          message: queue[i],
          position: i + 1,
          count: queue.length,
          onNow: canAct && caps.steer && running
              ? () => _call('chat_steer', {
                  'client_id': queue[i].clientId,
                  'text': '',
                })
              : null,
          onEdit: canAct
              ? () async {
                  final q = queue[i];
                  final text = await askText(
                    context,
                    l.common_action_edit,
                    initial: q.text,
                  );
                  if (text == null || text.isEmpty) return;
                  await _call('chat_queue', {
                    'op': {'do': 'edit', 'client_id': q.clientId, 'text': text},
                  });
                }
              : null,
          onRemove: canAct
              ? () => _call('chat_queue', {
                  'op': {'do': 'remove', 'client_id': queue[i].clientId},
                })
              : null,
        ),
    ];
  }

  ComposerSpec _composer(
    AppLocalizations l, {
    required bool canAct,
    required bool canApprove,
    required bool running,
    required bool online,
    required bool empty,
    required ChatCapabilities caps,
    required HostInfo? host,
  }) {
    final state = _feed.state;
    final released = _feed.released;
    // A question waits: what is written in the box answers it. A secret is typed on the card only.
    final asked = canAct && !released
        ? state.asks.values
              .where((a) => a.question && !a.questions.any((q) => q.secret))
              .firstOrNull
        : null;
    // A call waits and no question: a written yes is the answer to it, never a message left behind it.
    final held = asked == null && canApprove && !released
        ? [
            for (final a in state.asks.values)
              if (!a.question) a,
          ]
        : const <ChatAsk>[];
    return ComposerSpec(
      enabled: canAct && !released,
      voice: true,
      autofocus: _feed.loaded && empty,
      note: canAct ? null : l.mobile_chat_view_only,
      photos: caps.images,
      files: true,
      maxFiles: (host?.limits ?? const HostLimits()).files,
      maxFileBytes: (host?.limits ?? const HostLimits()).fileBytes,
      steer: asked == null && running && caps.steer,
      onAnswer: asked == null && held.isEmpty
          ? null
          : asked == null
          ? (text) => _written(l, held, text, steer: running && caps.steer)
          : (text) async {
              final answers = answersOf(asked, _chosen, text);
              return answers != null &&
                  await _answer(asked, {'answers': answers});
            },
      model: state.options.modelNow?.label,
      onModel:
          _feed.loaded &&
              canAct &&
              (caps.models || caps.effort || caps.modes && canApprove)
          ? () => _options(caps, host)
          : null,
      hint: asked != null
          ? l.mobile_chat_ask_write
          : !online
          ? l.mobile_crew_chat_composer_hint_offline
          : running && !caps.steer
          ? l.mobile_chat_hint_queues
          : null,
      onStop: running && canAct ? () => _call('chat_stop', const {}) : null,
      onCommands: canAct && !released ? _commands : null,
    );
  }

  /// How old what is on screen is.
  Widget _banner(
    AppLocalizations l, {
    required bool away,
    required bool connected,
  }) => away
      ? StaleLine(l.mobile_chat_away_banner(device.name))
      : !connected
      ? StaleLine(l.mobile_agents_tab_reconnecting(device.name))
      : _feed.error != null && _feed.loaded
      ? StaleLine(l.mobile_agents_tab_not_updated, onRetry: _feed.load)
      : const SizedBox.shrink();

  /// What the person said at the head of a turn.
  List<Widget> _said(
    BuildContext context,
    ChatTurn t,
    Said prompt, {
    required bool running,
  }) {
    final c = AtlasColors.of(context);
    final small = Theme.of(context).textTheme.bodySmall!;
    final said = cutFiles(prompt.text);
    return [
      if (said.text.isNotEmpty)
        if (prompt.from case final from?)
          AgentWords(from, said.text)
        else
          UserBubble(said.text),
      if (said.files.isNotEmpty)
        Text(
          said.files.join(', '),
          textAlign: TextAlign.end,
          style: small.copyWith(color: c.muted),
        ),
      if (prompt.pictures.isNotEmpty)
        Align(
          alignment: Alignment.centerRight,
          child: _thumbs(prompt.pictures, end: true),
        ),
      if (_feed.state.sends[prompt.clientId] case final send?
          // Read, and nothing came yet: "got it".
          when send != 'read' || running && t.run.items.isEmpty)
        Text(
          switch (send) {
            'accepted' => context.l10n.mobile_chat_send_accepted,
            'read' => context.l10n.mobile_chat_send_got,
            'unknown' => context.l10n.mobile_chat_send_unconfirmed,
            _ => context.l10n.mobile_chat_send_not_taken,
          },
          textAlign: TextAlign.end,
          style: small.copyWith(color: c.muted),
        ),
      const SizedBox(height: Space.sm),
    ];
  }
}
