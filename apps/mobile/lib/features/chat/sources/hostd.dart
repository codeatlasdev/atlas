/// A chat of the computer (hostd's own record), of any engine.
library;

import 'dart:async';
import 'dart:convert';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_avatar.dart';
import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/chat_wire.dart';
import 'package:atlas_mobile/core/protocol/command_risk.dart';
import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';
import 'package:atlas_mobile/core/ui/agent_logo.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/ui/route_page.dart';
import 'package:atlas_mobile/features/agents/chat/ask_dialog.dart';
import 'package:atlas_mobile/features/agents/chat/stale_line.dart';
import 'package:atlas_mobile/features/agents/timeline/chat_messages.dart';
import 'package:atlas_mobile/features/chat/cards.dart';
import 'package:atlas_mobile/features/chat/chat_screen.dart';
import 'package:atlas_mobile/features/chat/outbox.dart';
import 'package:atlas_mobile/features/chat/profile.dart';
import 'package:atlas_mobile/features/chat/source.dart';
import 'package:atlas_mobile/features/chat/thread_feed.dart';
import 'package:atlas_mobile/features/chat/viewer.dart';
import 'package:atlas_mobile/features/crew/run/run_activity.dart';
import 'package:atlas_mobile/features/crew/run/run_view.dart';

part 'hostd_view.dart';

/// A permission mode and an effort in the words the desktop uses; one this build does not know keeps its own.
String modeName(AppLocalizations l, String mode) => switch (mode) {
  'default' || 'manual' => l.mobile_chat_mode_ask,
  'acceptEdits' => l.mobile_chat_mode_edits,
  'plan' => l.mobile_chat_mode_plan,
  'auto' => l.mobile_chat_mode_auto,
  'dontAsk' => l.mobile_chat_mode_deny,
  'bypassPermissions' => l.mobile_crew_mode_bypass,
  _ => mode,
};

String effortName(AppLocalizations l, String effort) => switch (effort) {
  'minimal' => l.mobile_chat_effort_minimal,
  'low' => l.mobile_chat_effort_low,
  'medium' => l.mobile_chat_effort_medium,
  'high' => l.mobile_chat_effort_high,
  'xhigh' => l.mobile_chat_effort_xhigh,
  'max' => l.mobile_chat_effort_max,
  'auto' => l.mobile_chat_effort_auto,
  'off' => l.mobile_chat_effort_off,
  _ => effort,
};

class HostdChatSource extends ChatSource {
  HostdChatSource(this.device, this.conversation, {this.title});

  @override
  final MacDevice device;
  final String conversation;

  /// What the list called it, until the computer says.
  final String? title;

  late WidgetRef _ref;
  late BuildContext _context;
  bool _disposed = false;
  Object? _error;
  late final ChatFeed _feed = ChatFeed(conversation, _link)
    ..addListener(_changed);
  late final AppLifecycleListener _life;
  final _pictures = <String, Future<Uint8List?>>{};

  /// What is chosen in the question card on screen.
  final Chosen _chosen = {};

  @override
  ChatKey get key =>
      (kind: TargetKind.chat, node: device.nodeId, id: conversation);

  Multiplexer? _link() => _disposed ? null : liveMux(_ref, device);

  void _changed() {
    if (!_disposed) notifyListeners();
  }

  @override
  void start(WidgetRef ref) {
    _ref = ref;
    // Whatever was pushed while the app was away is read back.
    _life = AppLifecycleListener(onShow: () => unawaited(_feed.load()));
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!_disposed) unawaited(_feed.load());
    });
  }

  @override
  void dispose() {
    _disposed = true;
    _life.dispose();
    _feed.dispose();
    super.dispose();
  }

  @override
  Outgoing prepare(Outgoing message) {
    final state = _feed.state;
    final running = _feed.view?['running'] == true || _turnOpen(state);
    final steer =
        running && (_feed.view?['capabilities'] as Map?)?['steer'] == true;
    return Outgoing(
      id: message.id,
      to: message.to,
      text: message.text,
      files: message.files,
      steer: steer,
      at: message.at,
    );
  }

  static bool _turnOpen(ChatThreadState s) =>
      s.turns.isNotEmpty &&
      s.turns.last.ended == null &&
      s.turns.last.run.phase != null;

  /// A command of the chat; a refusal is said above the composer.
  Future<bool> _call(String cmd, Map<String, Object?> args) async {
    _error = null;
    Map<String, dynamic> reply;
    try {
      final mux = await requireMuxOf(_ref, device);
      reply = await mux.call(cmd, {'conversation': conversation, ...args});
    } on DeviceUnavailable catch (e) {
      _error = e.message;
      _changed();
      return false;
    }
    if (_disposed) return false;
    if (reply['ok'] != true) {
      _error = HostRefusal.fromReply(reply, computer: true);
    }
    // What changed comes as pushes; the view is read for what does not.
    unawaited(_feed.load());
    _changed();
    return reply['ok'] == true;
  }

  Future<bool> _answer(ChatAsk ask, Map<String, Object?> answer) async {
    HapticFeedback.mediumImpact();
    final went = await _call('chat_answer', {'ask': ask.id, 'answer': answer});
    if (went) _chosen.clear();
    return went;
  }

  /// Words written while [held] calls wait. A yes allows the one call that is safe to allow by a word; one that
  /// says more, or a call that must be read, is left for its button.
  Future<bool> _written(
    AppLocalizations l,
    List<ChatAsk> held,
    String text, {
    required bool steer,
  }) async {
    final yes = readsAsYes(text);
    if (yes == null) {
      await _ref
          .read(outboxProvider.notifier)
          .add(
            device,
            prepare(Outgoing(id: newClientId(), to: key, text: text)),
          );
      return true;
    }
    final command = held.first.input?['command'];
    if (yes == Yes.yes &&
        held.length == 1 &&
        !(command is String && graveCommand(command))) {
      return _answer(held.first, {'allow': true});
    }
    _error = l.mobile_chat_yes_button;
    _changed();
    return false;
  }

  Future<void> _commands() async {
    final context = _context;
    final Multiplexer mux;
    try {
      mux = await requireMuxOf(_ref, device);
    } on DeviceUnavailable {
      return;
    }
    final reply = await mux.call('chat_commands', {
      'conversation': conversation,
    });
    if (_disposed || !context.mounted || reply['ok'] != true) return;
    final commands = [
      for (final c in (reply['data'] as Map)['commands'] as List? ?? const [])
        (c as Map).cast<String, dynamic>(),
    ];
    final picked = await showModalBottomSheet<Map<String, dynamic>>(
      context: context,
      showDragHandle: true,
      isScrollControlled: true,
      backgroundColor: AtlasColors.of(context).overlay,
      builder: (sheet) => SafeArea(
        child: ConstrainedBox(
          constraints: BoxConstraints(
            maxHeight: MediaQuery.sizeOf(sheet).height * .6,
          ),
          child: commands.isEmpty
              ? Padding(
                  padding: const EdgeInsets.all(Space.lg),
                  child: Text(context.l10n.mobile_chat_no_commands),
                )
              : ListView.builder(
                  shrinkWrap: true,
                  itemCount: commands.length,
                  itemBuilder: (_, i) => ListTile(
                    title: Text('/${commands[i]['name']}'),
                    subtitle: commands[i]['description'] == null
                        ? null
                        : Text(
                            '${commands[i]['description']}',
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                          ),
                    onTap: () => Navigator.pop(sheet, commands[i]),
                  ),
                ),
        ),
      ),
    );
    if (picked == null || _disposed || !context.mounted) return;
    var text = picked['run'] as String? ?? '/${picked['name']}';
    if (picked['hint'] != null) {
      final more = await askText(context, '${picked['hint']}');
      if (more == null || _disposed) return;
      if (more.isNotEmpty) text = '$text $more';
    }
    await _ref
        .read(outboxProvider.notifier)
        .add(device, prepare(Outgoing(id: newClientId(), to: key, text: text)));
  }

  /// Model, effort and permission mode, as the engine offers them.
  Future<void> _options(ChatCapabilities caps, HostInfo? host) async {
    final context = _context;
    final l = context.l10n;
    await showModalBottomSheet<void>(
      context: context,
      showDragHandle: true,
      isScrollControlled: true,
      backgroundColor: AtlasColors.of(context).overlay,
      builder: (sheet) => ListenableBuilder(
        listenable: _feed,
        builder: (sheet, _) {
          final o = _feed.state.options;
          List<Widget> pick(
            String title,
            String field,
            List<(String, String)> choices,
            String? current,
          ) => [
            if (choices.isNotEmpty) ...[
              ListTile(
                title: Text(title, style: Theme.of(sheet).textTheme.titleSmall),
              ),
              for (final (id, label) in choices)
                ListTile(
                  dense: true,
                  title: Text(label),
                  trailing: id == current ? const Icon(Icons.check) : null,
                  onTap: () => _call('chat_options', {field: id}),
                ),
            ],
          ];
          return SafeArea(
            child: ConstrainedBox(
              constraints: BoxConstraints(
                maxHeight: MediaQuery.sizeOf(sheet).height * .7,
              ),
              child: ListView(
                shrinkWrap: true,
                children: [
                  if (caps.models)
                    ...pick(l.mobile_chat_options_model, 'model', [
                      for (final m in o.models) (m.id, m.label),
                    ], o.modelNow?.id),
                  if (caps.effort)
                    ...pick(l.mobile_chat_options_effort, 'effort', [
                      for (final e in o.effortsNow) (e, effortName(l, e)),
                    ], o.effort),
                  if (caps.modes && (host?.canApprove ?? true))
                    ...pick(l.mobile_chat_options_mode, 'mode', [
                      for (final m in o.modes) (m, modeName(l, m)),
                    ], o.mode),
                ],
              ),
            ),
          );
        },
      ),
    );
  }

  Future<void> _profile(ChatProfile profile, {bool crewmate = false}) async {
    final context = _context;
    final result = await showChatProfile(
      context,
      device: device,
      conversation: conversation,
      profile: profile,
      crewmate: crewmate,
    );
    if (result == null || _disposed || !context.mounted) return;
    unawaited(_feed.load());
    if (crewmate) {
      await pushScreen<void>(
        context,
        ChatScreen.crewmate(device: device, crewmateId: result),
      );
    }
  }

  Future<Uint8List?> _picture(String hash) => _pictures[hash] ??= () async {
    final mux = _link();
    final reply = await mux?.call('chat_picture', {
      'conversation': conversation,
      'hash': hash,
      'thumb': true,
    });
    final data = reply?['ok'] == true ? (reply!['data'] as Map)['data'] : null;
    if (data is String) return base64.decode(data);
    // Not kept: asked again next time it is drawn.
    unawaited(Future.microtask(() => _pictures.remove(hash)));
    return null;
  }();

  /// The picture as it was sent, not the thumbnail of the thread.
  Future<({Uint8List bytes, String mime})?> _whole(String hash) async {
    final reply = await _link()?.call('chat_picture', {
      'conversation': conversation,
      'hash': hash,
    });
    final data = reply?['ok'] == true ? (reply!['data'] as Map) : null;
    final encoded = data?['data'];
    return encoded is String
        ? (
            bytes: base64.decode(encoded),
            mime: data!['media'] as String? ?? 'image/png',
          )
        : null;
  }

  Widget _thumbs(List<String> hashes, {bool end = false}) => Wrap(
    alignment: end ? WrapAlignment.end : WrapAlignment.start,
    spacing: Space.sm,
    runSpacing: Space.sm,
    children: [
      for (final hash in hashes)
        FutureBuilder<Uint8List?>(
          key: ValueKey(hash),
          future: _picture(hash),
          builder: (context, got) {
            final bytes = got.data;
            return ClipRRect(
              borderRadius: BorderRadius.circular(12),
              child: SizedBox(
                width: 120,
                height: 90,
                child: bytes == null
                    ? ColoredBox(
                        color: AtlasColors.of(context).overlay,
                        child: const Icon(Icons.image_outlined),
                      )
                    : Semantics(
                        button: true,
                        image: true,
                        label: context.l10n.mobile_chat_picture,
                        child: GestureDetector(
                          onTap: () => openPicture(
                            context,
                            name: context.l10n.mobile_chat_picture,
                            small: bytes,
                            full: () => _whole(hash),
                          ),
                          child: Image.memory(
                            bytes,
                            fit: BoxFit.cover,
                            cacheWidth: 360,
                          ),
                        ),
                      ),
              ),
            );
          },
        ),
    ],
  );

  /// One turn: what was asked and what came of it.
  Widget _turn(
    BuildContext context,
    ChatTurn t,
    bool running, {
    required bool away,
  }) {
    final c = AtlasColors.of(context);
    final small = Theme.of(context).textTheme.bodySmall!;
    final state = switch (t.ended) {
      'done' => TurnState.done,
      'failed' => TurnState.failed,
      'cancelled' => TurnState.cancelled,
      _ when !running => TurnState.done,
      _ when t.run.phase == 'waiting' => TurnState.waiting,
      _ => TurnState.running,
    };
    final live = t.live.values.join('\n\n');
    final started = t.startedAt == 0 ? null : t.startedAt ~/ 1000;
    final finished = t.endedAt == 0 ? null : t.endedAt ~/ 1000;
    var view = viewRun(
      t.run,
      state,
      liveText: live.isNotEmpty,
      asked: running && _feed.state.asks.isNotEmpty,
      startedAt: t.startedAt == 0 ? null : t.startedAt,
    );
    // A turn of a computer that does not answer has no "now": only what it was doing when last seen.
    final unseen =
        away && (state == TurnState.running || state == TurnState.waiting);
    if (unseen) {
      view = RunView(view.blocks, null, unfinished: view.unfinished);
    }
    final prompt = t.prompt;
    // A settled turn's answer is its last message, drawn whole under the fold.
    final answer = state == TurnState.done
        ? t.run.items
              .whereType<MessageItem>()
              .where((m) => m.last && m.parent == null)
              .lastOrNull
        : null;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (prompt != null) ..._said(context, t, prompt, running: running),
        RunBlocks(
          view: view,
          run: t.run,
          running: state == TurnState.running || state == TurnState.waiting,
          state: state,
          live: live.isEmpty ? null : live,
          from: started,
          to: finished,
          pictures: (pictures, {required stage}) => _thumbs([
            for (final p in pictures)
              if (p.hash != null) p.hash!,
          ]),
          openChild: (child) {
            final chat = child.chat;
            return chat == null
                ? null
                : () => pushScreen<void>(
                    context,
                    ChatScreen.chat(
                      device: device,
                      conversation: chat,
                      title: child.name,
                    ),
                  );
          },
        ),
        if (unseen)
          Text(
            context.l10n.mobile_chat_last_seen_working,
            style: small.copyWith(color: c.muted),
          ),
        if (answer != null && answer.text.isNotEmpty)
          Padding(
            padding: const EdgeInsets.only(top: Space.sm),
            child: AssistantText(answer.text),
          ),
      ],
    );
  }

  /// Says something to one running helper of the chat.
  Future<void> _tell(ChildItem child) async {
    final context = _context;
    final text = await askText(
      context,
      context.l10n.mobile_chat_helper_tell(child.name),
    );
    if (text == null || text.isEmpty || _disposed) return;
    await _ref
        .read(outboxProvider.notifier)
        .add(
          device,
          Outgoing(id: newClientId(), to: key, text: text, helper: child.id),
        );
  }

  /// What the turn under way is doing.
  String _working(AppLocalizations l, ChatTurn t) {
    final live = viewRun(
      t.run,
      t.run.phase == 'waiting' ? TurnState.waiting : TurnState.running,
      liveText: t.live.isNotEmpty,
      asked: _feed.state.asks.isNotEmpty,
      startedAt: t.startedAt == 0 ? null : t.startedAt,
    ).live;
    return live == null
        ? l.mobile_agents_agent_info_working
        : liveWords(l, live);
  }

  @override
  ChatModel watch(BuildContext context, WidgetRef ref) {
    _ref = ref;
    _context = context;
    final l = context.l10n;
    _listen(ref);
    final away = ref.watch(computerAwayProvider(device));
    final connection = ref.watch(connectionNotifierProvider(device));
    final connected = connection.value != null;
    final online = connected && !away;
    if (connected && !_feed.loaded && _feed.error == null) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!_disposed && !_feed.loaded) unawaited(_feed.load());
      });
    }
    final host = ref.watch(hostInfoProvider(device)).value;
    final canAct = host?.canAct ?? true;
    final canApprove = host?.canApprove ?? true;
    final view = _feed.view ?? const <String, dynamic>{};
    final state = _feed.state;
    final caps = ChatCapabilities.fromJson(
      (view['capabilities'] as Map?)?.cast<String, dynamic>() ?? const {},
    );
    final profile = ChatProfile.fromJson(
      (view['profile'] as Map?)?.cast<String, dynamic>(),
    );
    final agent = view['agent'] as String? ?? '';
    final running = _turnOpen(state) || view['running'] == true;
    final name =
        profile.name ??
        view['title'] as String? ??
        title ??
        (agent.isEmpty ? '' : agentLabel(l, agent));

    final entries = <ThreadEntry>[
      for (final t in state.turns)
        ThreadEntry(
          t.id,
          (context) =>
              _turn(context, t, running && t == state.turns.last, away: away),
          at: t.startedAt == 0 ? null : t.startedAt ~/ 1000,
        ),
    ];
    final feedError = _feed.error;

    return ChatModel(
      thread: conversation,
      title: name,
      subtitle: away && running ? l.mobile_chat_last_seen_working : null,
      working: running && !away && state.turns.isNotEmpty
          ? (l) => _working(l, state.turns.last)
          : null,
      needs: state.asks.isEmpty
          ? null
          : state.asks.values.every((a) => a.question)
          ? l.mobile_inbox_attention_cards_asked_something
          : l.mobile_inbox_attention_cards_waiting_approval,
      tint: agentTint(agent),
      avatar: profile.look == null
          ? AgentLogo(agent, size: 30)
          : Crewmate(
              seed: conversation,
              look: profile.look,
              state: CrewState.idle,
              size: 30,
            ),
      onTitle: _feed.loaded && canAct ? () => _profile(profile) : null,
      menu: _menu(l, profile, canAct: canAct, host: host),
      banner: (_) => _banner(l, away: away, connected: connected),
      entries: entries,
      older: _feed.more,
      firstHeld: _feed.firstSeq,
      onOlder: _feed.more ? _feed.loadOlder : null,
      loading: !_feed.loaded && feedError == null,
      error: _problem(l),
      empty: _feed.loaded && entries.isEmpty ? const ChatEmpty() : null,
      onRefresh: _feed.load,
      asking: state.asks.isNotEmpty,
      footer: _footer(
        context,
        canAct: canAct,
        canApprove: canApprove,
        running: running,
        caps: caps,
      ),
      composer: _composer(
        l,
        canAct: canAct,
        canApprove: canApprove,
        running: running,
        online: online,
        empty: entries.isEmpty,
        caps: caps,
        host: host,
      ),
    );
  }

  /// Follows the link and what the computer pushes of this chat.
  void _listen(WidgetRef ref) {
    ref.listen(connectionNotifierProvider(device), (prev, next) {
      if (next.value != null && !identical(prev?.value, next.value)) {
        unawaited(_feed.load());
      }
    });
    ref.listen(devicePushEventsProvider(device), (_, next) {
      final e = next.value;
      if (e?['conversation'] != conversation) return;
      switch (e!['ev']) {
        case 'chat_run' || 'chat_text':
          _feed.push(e);
        case 'agent_session':
          unawaited(_feed.load());
      }
    });
  }
}
