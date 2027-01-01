/// A crewmate: its thread of tasks and replies, the approvals it waits on, and what its header offers (profile,
/// permission mode, read aloud, stop).
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/approval_answered.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_run.dart' show RunState;
import 'package:atlas_mobile/core/protocol/reply_error.dart';
import 'package:atlas_mobile/core/protocol/voice_verdict.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';
import 'package:atlas_mobile/core/ui/async_view.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/computer_state.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/protocol_banner.dart';
import 'package:atlas_mobile/core/ui/route_page.dart';
import 'package:atlas_mobile/core/voice/dictation.dart';
import 'package:atlas_mobile/core/voice/platform_speech.dart';
import 'package:atlas_mobile/core/voice/read_aloud.dart';
import 'package:atlas_mobile/features/crew/run/run_view.dart';
import 'package:atlas_mobile/features/crew/run/run_activity.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_avatar.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';
import 'package:atlas_mobile/features/crew/command_id.dart';
import 'package:atlas_mobile/features/crew/chat/presence.dart';
import 'package:atlas_mobile/features/crew/chat/presence_row.dart';
import 'package:atlas_mobile/features/crew/people/people_provider.dart';
import 'package:atlas_mobile/features/crew/chat/approval_bubble.dart';
import 'package:atlas_mobile/features/crew/chat/attachments.dart';
import 'package:atlas_mobile/features/chat/outbox.dart';
import 'package:atlas_mobile/features/chat/source.dart';
import 'package:atlas_mobile/features/crew/crew_status.dart';
import 'package:atlas_mobile/features/crew/chat/read_aloud_toggle.dart';
import 'package:atlas_mobile/features/crew/chat/task_thread.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/crew_updating.dart';
import 'package:atlas_mobile/features/crew/crew_text.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/features/crew/permissions/approval_actions.dart';
import 'package:atlas_mobile/features/crew/permissions/crewmate_mode_control.dart';
import 'package:atlas_mobile/features/crew/permissions/mode_button.dart';
import 'package:atlas_mobile/features/crew/permissions/mode_text.dart';
import 'package:atlas_mobile/features/crew/profile/crewmate_profile_screen.dart';
import 'package:atlas_mobile/features/crew/run/crew_run_provider.dart';
import 'package:atlas_mobile/core/ui/problem.dart';

class CrewChatSource extends ChatSource {
  CrewChatSource(this.device, this.crewmateId, {this.scrollToTaskId});

  @override
  final MacDevice device;
  final String crewmateId;

  /// When set, the thread scrolls to this task after the first frame.
  final String? scrollToTaskId;

  late WidgetRef _ref;
  late BuildContext _context;
  bool _disposed = false;

  @override
  ChatKey get key =>
      (kind: TargetKind.crew, node: device.nodeId, id: crewmateId);

  void _changed() {
    if (!_disposed) notifyListeners();
  }

  @override
  void typed(String text) =>
      text.trim().isEmpty ? _presence.stoppedTyping() : _presence.typing();

  /// This phone's chat, said to hostd while it is open, and who else is in it (#1316).
  late final ChatPresence _presence;
  List<Here> _here = const [];
  final Set<String> _expanded = {};

  /// The calls this chat has seen held, by request: what a resolved card shows of the call once it left the crewmate.
  final Map<String, CrewmatePendingApproval> _held = {};

  /// Calls this phone answered: hostd's `answered_by` for them names this phone's person, who needs no card for it.
  final Set<String> _mine = {};

  /// Calls another person answered first, by task: they stay in the thread, resolved (#1315).
  final Map<String, (CrewmatePendingApproval, ApprovalAnswered)> _answeredBy =
      {};

  /// Which finished tasks are new to this chat: only those are read aloud, never the history.
  final _spokenReplies = SpokenReplies();

  // Task id → GlobalKey for scroll-to-task from the board.
  final Map<String, GlobalKey> _taskKeys = {};

  /// The tasks the thread has shown. What the first answer holds is history: it is simply there, complete, from
  /// the first frame. A task that turns up after that (yours, or one from the desktop) arrives with a motion.
  Set<String>? _known;

  /// The tasks that arrived within the last moment: only these play the arrival, also when scrolled to later.
  final Set<String> _arriving = {};
  Timer? _arrivedTimer;

  void _noteArrivals(List<CrewmateTask> tasks) {
    final known = _known;
    if (known == null) {
      _known = {for (final t in tasks) t.id};
      return;
    }
    var fresh = false;
    for (final t in tasks) {
      if (known.add(t.id)) {
        _arriving.add(t.id);
        fresh = true;
      }
    }
    if (fresh) {
      _arrivedTimer?.cancel();
      _arrivedTimer = Timer(const Duration(seconds: 1), _arriving.clear);
    }
  }

  /// The app leaves the screen and comes back: the run says what happened meanwhile.
  late final AppLifecycleListener _life;

  @override
  void start(WidgetRef ref) {
    _ref = ref;
    _life = AppLifecycleListener(
      onHide: () => _ref.read(crewRunProvider(device).notifier).leave(),
      onShow: () {
        final thread = _ref.read(crewmateTasksProvider((device, crewmateId)));
        for (final t in thread.value ?? const <CrewmateTask>[]) {
          if (t.state != 'running') continue;
          unawaited(
            ref
                .read(crewRunProvider(device).notifier)
                .comeBack(crewmateId, t.id),
          );
        }
      },
    );
    // A thread this phone already read is on screen at once, and is read again behind it.
    final thread = crewmateTasksProvider((device, crewmateId));
    if (_ref.read(thread.exists)) _ref.invalidate(thread);
    // A reply that finishes while this chat is open is read aloud (when the switch is on). A thread that is being
    // read again is skipped: the cached copy shown meanwhile must not become "the history" the new one is
    // compared with.
    ref.listenManual(thread, fireImmediately: true, (_, next) {
      if (next.isLoading || !next.hasValue) return;
      final text = _spokenReplies.observe(next.requireValue);
      if (text.isNotEmpty && _ref.read(readAloudProvider)) _speak(text);
    });
    _presence = ChatPresence(
      crewmateId: crewmateId,
      call: (args) async {
        final mux = await requireMuxOf(_ref, device);
        final resp = await mux.call('crew_presence_set', args);
        if (resp['ok'] != true) {
          throw StateError(replyError(resp));
        }
        return (resp['data'] as Map?)?.cast<String, dynamic>() ?? const {};
      },
      onPeople: (people) {
        _here = people;
        _changed();
      },
    );
    // Only a server with several people has anyone to show: one person's chat tells hostd nothing.
    ref.listenManual(crewPeopleProvider(device), fireImmediately: true, (
      _,
      next,
    ) {
      if (next.value?.shared == true) _presence.open();
    });
    if (scrollToTaskId != null) {
      WidgetsBinding.instance.addPostFrameCallback(
        (_) => _scrollToTask(scrollToTaskId!),
      );
    }
  }

  /// The run stops being followed once the chat is gone.
  @override
  void leave() {
    final run = crewRunProvider(device);
    if (_ref.read(run.exists)) _ref.read(run.notifier).leave();
  }

  @override
  void dispose() {
    _disposed = true;
    _life.dispose();
    _arrivedTimer?.cancel();
    _presence.close();
    super.dispose();
  }

  void _scrollToTask(String taskId) {
    final key = _taskKeys[taskId];
    if (key?.currentContext == null) return;
    Scrollable.ensureVisible(
      key!.currentContext!,
      duration: const Duration(milliseconds: 400),
      curve: Curves.easeInOut,
      alignment: 0.1,
    );
  }

  /// A read-only task's card: the same request as a new task that may change things, with the images the owner
  /// sent. Never the old task upgraded: it is a new one, and the owner pressed the button.
  Future<void> _runAgain(CrewmateTask t) async {
    final outbox = _ref.read(outboxProvider.notifier);
    final files = <Attachment>[];
    try {
      final mux = await requireMuxOf(_ref, device);
      await outbox.ready;
      for (final a in t.ownerImages) {
        final got = await fetchAttachment(
          mux.call,
          crewmateId: crewmateId,
          taskId: t.id,
          name: a.name,
        );
        files.add(
          outbox.keep(
            name: a.name,
            mime: got.mime,
            image: true,
            bytes: got.bytes,
          ),
        );
      }
    } on StateError catch (e) {
      if (_context.mounted) {
        ScaffoldMessenger.of(_context).showSnackBar(problemSnackBar(e));
      }
      return;
    } on DeviceUnavailable catch (e) {
      if (_context.mounted) {
        ScaffoldMessenger.of(_context)
            .showSnackBar(SnackBar(content: Text(e.message)));
      }
      return;
    }
    await outbox.add(
      device,
      Outgoing(id: newClientId(), to: key, text: t.prompt, files: files),
    );
  }

  /// The answer to a pending tool approval (Allow once, Allow for this task, Deny, with a comment). Offline, or
  /// when hostd refuses, the approval stays pending and this says why.
  Future<void> _approve(CrewmatePendingApproval pa, ApprovalDecision d) async {
    _mine.add(pa.req);
    try {
      await answerApproval(
        _ref,
        device,
        pa,
        d.allow,
        scope: d.scope,
        comment: d.comment,
      );
    } catch (e) {
      _mine.remove(pa.req);
      if (_context.mounted) {
        ScaffoldMessenger.of(_context)
            .showSnackBar(problemSnackBar(approvalFailure(_context.l10n, e)));
      }
    }
  }

  /// A spoken answer to a pending approval: when hostd decides it, it was this phone's person who answered.
  Future<VoiceVerdict> _byVoice(
    CrewmatePendingApproval pa,
    String words,
    String lang,
  ) async {
    _mine.add(pa.req);
    try {
      final verdict = await answerApprovalByVoice(
        _ref,
        device,
        pa,
        words,
        lang,
      );
      if (!verdict.kind.decided) _mine.remove(pa.req);
      return verdict;
    } catch (_) {
      _mine.remove(pa.req);
      rethrow;
    }
  }

  /// The switch: this phone only. Turning it on also asks hostd to have this crewmate write a line for listening
  /// (`spoken_replies`); turning it off silences the voice and leaves the crewmate's setting alone (other
  /// phones may still read it, and the crewmate's settings own it). A refusal is said, the voice stays on: hostd
  /// then speaks the first sentences of the reply.
  Future<void> _setReadAloud(bool on, CrewmateEntry? crewmate) async {
    final speech = _ref.read(speechControllerProvider);
    await _ref.read(readAloudProvider.notifier).set(on);
    if (!on) {
      await speech.stop();
      return;
    }
    if (crewmate == null || crewmate.spokenReplies) return;
    try {
      final mux = await requireMuxOf(_ref, device);
      final resp = await mux.call('crewmate_update', {
        'id': crewmateId,
        'spoken_replies': true,
      });
      if (resp['ok'] != true) {
        throw StateError(replyError(resp));
      }
      _ref.invalidate(crewProvider(device));
    } on Object catch (e) {
      if (_context.mounted) {
        ScaffoldMessenger.of(_context).showSnackBar(
          problemSnackBar(
            explained(
              _context.l10n,
              e,
              _context.l10n.mobile_voice_read_aloud_flag_failed,
            ),
          ),
        );
      }
    }
  }

  /// Reads [text] in the app's language.
  void _speak(String text) {
    final tag = dictationLocaleTag(Localizations.localeOf(_context));
    unawaited(_ref.read(speechControllerProvider).speak(text, tag));
  }

  Future<void> _cancel(String taskId) async {
    HapticFeedback.mediumImpact();
    final Multiplexer mux;
    try {
      mux = await requireMuxOf(_ref, device);
    } on DeviceUnavailable catch (e) {
      if (_context.mounted) {
        ScaffoldMessenger.of(_context)
            .showSnackBar(SnackBar(content: Text(e.message)));
      }
      return;
    }
    await withCommandId(
      'cancel:$crewmateId:$taskId',
      (commandId) => mux.call('crewmate_cancel', {
        'id': crewmateId,
        'task': taskId,
        'command_id': commandId,
      }),
    );
    _ref.invalidate(crewmateTasksProvider((device, crewmateId)));
  }

  void _openProfile(CrewmateEntry crewmate, String hostName) {
    pushScreen<void>(
      _context,
      CrewmateProfileScreen(device: device, crewmateId: crewmateId),
    );
  }

  @override
  ChatModel watch(BuildContext context, WidgetRef ref) {
    _ref = ref;
    _context = context;
    final c = AtlasColors.of(context);
    final l = context.l10n;

    // Task pushes are handled by crewmateTasksProvider itself (isTaskPushFor); an answered approval changes the
    // crewmate row (its pending approval), so the list reloads.
    ref.listen(devicePushEventsProvider(device), (_, next) {
      next.whenData((ev) {
        final here = presencePush(ev, crewmateId);
        if (here != null) {
          _here = here;
          _changed();
        }
        if (ev['ev'] == 'agent_approval_done') {
          ref.invalidate(crewProvider(device));
          final answered = ApprovalAnswered.tryParse(ev);
          final held = answered == null ? null : _held[answered.req];
          final task = held?.taskId;
          if (answered != null &&
              held != null &&
              task != null &&
              !_mine.contains(answered.req)) {
            _answeredBy[task] = (held, answered);
            _changed();
          }
        }
      });
    });
    // A task the server took: the thread is read again.
    ref.listen(outboxProvider, (prev, next) {
      if ((prev ?? const []).any((o) => o.to == key && !next.contains(o))) {
        ref.invalidate(crewmateTasksProvider((device, crewmateId)));
      }
    });
    // A tap anywhere silences the voice that reads replies.
    final people = ref.watch(crewPeopleProvider(device)).value;
    final readAloud = ref.watch(readAloudProvider);
    final speech = ref.watch(speechControllerProvider);
    final canSpeak =
        ref
            .watch(
              speechAvailableProvider(
                dictationLocaleTag(Localizations.localeOf(context)),
              ),
            )
            .value ??
        false;
    final voiceOn =
        ref.watch(crewVoiceProvider(device)).value?.enabled ?? false;
    final crewData = ref.watch(crewProvider(device)).value;
    final crewmate = crewData?.crewmates
        .where((b) => b.id == crewmateId)
        .firstOrNull;
    final tasksAsync = ref.watch(crewmateTasksProvider((device, crewmateId)));
    // `value` keeps the last answer while the thread reloads or fails to refresh: the history stays, under the
    // offline strip. Without one yet it is a spinner or an error, never "Say hi".
    final tasks = tasksAsync.value ?? const <CrewmateTask>[];
    final loading = tasksAsync.isLoading && !tasksAsync.hasValue;
    if (tasksAsync.hasValue) _noteArrivals(tasks);
    final error = tasksAsync.hasValue ? null : tasksAsync.error;
    final online = ref.watch(connectionNotifierProvider(device)).value != null;
    final pa = crewmate?.pendingApproval;
    if (pa != null) _held[pa.req] = pa;
    final queued = crewmate?.queued ?? 0;
    final host = ref.watch(hostInfoProvider(device)).value;
    final canAct = host?.canAct ?? true;
    final canApprove = host?.canApprove ?? true;

    // Derive approval task id from pane key.
    String? approvalTaskId;
    if (pa != null) {
      final parts = pa.paneKey.split(':');
      if (parts.length >= 3) approvalTaskId = parts[2];
    }
    final name = crewmate?.name ?? '';
    final hostName = crewData?.hostName ?? device.name;
    final state = CrewState.of(crewmate?.state ?? 'idle', online: online);
    final running = tasks.where((t) => t.state == 'running').firstOrNull;
    // A run drawn in words has its own live row: one, not two.
    final saysItself =
        running != null &&
        ref.watch(
          crewRunProvider(device).select((m) => m[running.id]?.rich ?? false),
        );

    final entries = <ThreadEntry>[];
    // Newest first in the list the server sends.
    for (var i = tasks.length - 1; i >= 0; i--) {
      final task = tasks[i];
      // A day's label goes above its oldest message.
      final day =
          i == tasks.length - 1 ||
          crewDayOf(task.ts) != crewDayOf(tasks[i + 1].ts);
      final asks = canApprove && approvalTaskId == task.id && pa != null;
      final recent = i < 5;
      entries.add(
        ThreadEntry(
          task.id,
          (context) => CrewmateTaskPair(
            key: _taskKeys.putIfAbsent(task.id, GlobalKey.new),
            task: task,
            enter: _arriving.contains(task.id),
            day: day
                ? crewDayLabel(context.l10n, task.ts, DateTime.now())
                : null,
            crewmateId: crewmateId,
            device: device,
            look: crewmate?.look,
            pendingApproval: asks ? pa : null,
            answeredApproval: _answeredBy[task.id],
            expanded: _expanded.contains(task.id),
            onToggle: () {
              _expanded.remove(task.id) || _expanded.add(task.id);
              _changed();
            },
            crewmateName: name,
            recent: recent,
            crewmates: crewData?.crewmates ?? const [],
            onRunAgain: _runAgain,
            people: people,
            onAnswer: asks ? (d) => _approve(pa, d) : null,
            loadInput: (pane, req) => loadApprovalInput(ref, device, pane, req),
            voiceAnswer: asks && voiceOn
                ? (words, lang) => _byVoice(pa, words, lang)
                : null,
          ),
        ),
      );
    }

    return ChatModel(
      onTouch: () => unawaited(ref.read(speechControllerProvider).stop()),
      title: name,
      titleSemantics: switch (state) {
        CrewState.working => l.mobile_crew_chat_header_state_working(name),
        CrewState.needsYou => l.mobile_crew_chat_header_state_needs_you(name),
        CrewState.offline => l.mobile_crew_chat_header_state_offline(name),
        CrewState.idle => l.mobile_crew_chat_header_state_idle(name),
      },
      avatar: Crewmate(
        seed: crewmateId,
        look: crewmate?.look,
        state: state,
        size: 34,
      ),
      onTitle: crewmate != null ? () => _openProfile(crewmate, hostName) : null,
      needs: pa != null
          ? l.mobile_inbox_attention_cards_waiting_approval
          : null,
      working: crewmate != null && running != null && !saysItself
          ? (l) {
              final live = viewRun(
                ref.read(crewRunProvider(device))[running.id] ??
                    const RunState(),
                turnStateOf(running),
                startedAt: running.startedAt == null
                    ? null
                    : running.startedAt! * 1000,
              ).live;
              return live == null
                  ? l.mobile_agents_agent_info_working
                  : liveWords(l, live);
            }
          : null,
      below: crewmate == null
          ? null
          : Stack(
              children: [
                Center(
                  child: ModeButton(
                    crewmate: crewmate,
                    onTap: () => showModeSheet(
                      context,
                      device: device,
                      crewmateId: crewmateId,
                    ),
                  ),
                ),
                // Only on a phone that has a voice for the app's language.
                if (canSpeak)
                  Positioned(
                    right: Space.md,
                    top: 0,
                    child: ReadAloudButton(
                      on: readAloud,
                      onChanged: (v) => _setReadAloud(v, crewmate),
                    ),
                  ),
              ],
            ),
      banner: (_) => ColoredBox(
        color: c.ground,
        child: Column(
          children: [
            ProtocolBanner(devices: [device]),
            if (ref.watch(crewUpdatingProvider(device)))
              Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: Space.lg,
                  vertical: Space.sm,
                ),
                child: Text(
                  // A message held for the server says what it waits for.
                  ref.read(outboxProvider).any((o) => o.to == key)
                      ? l.mobile_crew_status_waits_update(device.name)
                      : l.mobile_crew_status_updating(device.name),
                  style: Theme.of(context).textTheme.bodySmall!
                      .copyWith(color: c.muted),
                ),
              )
            else
              OfflineStrip(
                device: device,
                suffix: l.mobile_crew_chat_crewmate_chat_screen_history_shown,
              ),
          ],
        ),
      ),
      entries: entries,
      loading: loading,
      error: error == null
          ? null
          : AsyncView<void>(
              value: AsyncError<void>(error, StackTrace.empty),
              data: (_) => const SizedBox.shrink(),
              errorTitle:
                  l.mobile_crew_chat_crewmate_chat_screen_couldn_t_read_thread,
              onRetry: () =>
                  ref.invalidate(crewmateTasksProvider((device, crewmateId))),
            ),
      empty: tasks.isNotEmpty || loading || error != null
          ? null
          : EmptyState(
              icon: Crewmate(
                seed: crewmateId,
                look: crewmate?.look,
                state: state,
                size: 96,
              ),
              title: name.isEmpty
                  ? l.mobile_crew_chat_empty_title_new
                  : l.mobile_crew_chat_empty_title(name),
              // Made from a chat, it already knows that conversation: one press goes on from it.
              message: crewmate?.fromChat ?? false
                  ? l.mobile_chat_crew_knows
                  : l.mobile_crew_chat_empty_message,
              action:
                  (crewmate?.fromChat ?? false) &&
                      canAct &&
                      !crewmate!.isArchived
                  ? FilledButton(
                      onPressed: () => ref
                          .read(outboxProvider.notifier)
                          .add(
                            device,
                            prepare(
                              Outgoing(
                                id: newClientId(),
                                to: key,
                                text: l.mobile_chat_crew_go_on,
                              ),
                            ),
                          ),
                      child: Text(l.mobile_chat_crew_go_on),
                    )
                  : null,
            ),
      refusal: (r) => r.code == crewmateArchived ? crewmateRefusal(l, r) : null,
      footer: [
        // The approval that matches no task of the thread.
        if (pa != null && !canApprove)
          Padding(
            padding: const EdgeInsets.all(Space.md),
            child: Text(l.mobile_chat_ask_no_approve),
          )
        else if (pa != null && approvalTaskId == null)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: Space.md),
            child: CrewmateApprovalBubble(
              look: crewmate?.look,
              approval: pa,
              crewmateName: name,
              onAnswer: (d) => _approve(pa, d),
              loadInput: (pane, req) =>
                  loadApprovalInput(ref, device, pane, req),
              voiceAnswer: voiceOn
                  ? (words, lang) => _byVoice(pa, words, lang)
                  : null,
            ),
          ),
        if (people?.shared ?? false)
          PresenceRow(others: othersOf(_here, people!.me), people: people),
        if (queued > 0)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: Space.lg),
            child: Text(
              l.mobile_crew_chat_composer_tasks_queued(queued),
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.muted),
            ),
          ),
        // A speaker, while a reply is being read.
        SpeakingIndicator(speech: speech),
      ],
      composer: ComposerSpec(
        enabled: canAct && !(crewmate?.isArchived ?? false),
        note: canAct ? null : l.mobile_chat_view_only,
        photos: true,
        files: true,
        maxPictures: maxAttachments,
        maxFiles: maxAttachments,
        maxFileBytes: maxImageBytes,
        noFiles: host != null && !host.caps.contains('crew_files')
            ? l.mobile_chat_attach_crewmate_pictures_only(device.name)
            : null,
        needsText: true,
        // No strips above this thread: the read-only switch stays in sight at the largest text sizes.
        share: .65,
        voice: voiceOn,
        readOnlySwitch: true,
        onStop: running != null && canAct ? () => _cancel(running.id) : null,
        hint: switch (crewmate?.status) {
          'archived' => l.mobile_crew_status_composer_archived,
          'paused' => l.mobile_crew_status_composer_paused,
          _ => online ? null : l.mobile_crew_chat_composer_hint_offline,
        },
      ),
    );
  }
}
