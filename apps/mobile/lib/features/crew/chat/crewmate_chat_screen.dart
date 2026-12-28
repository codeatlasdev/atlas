/// The chat with one crewmate: header (back, who you are talking to, stop), the thread of
/// tasks and replies, the approval banner, the working row and the composer.
library;

import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/approval_answered.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/reply_error.dart';
import 'package:atlas_mobile/core/protocol/voice_verdict.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';
import 'package:atlas_mobile/core/ui/async_view.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/chat_reader.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/computer_state.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/protocol_banner.dart';
import 'package:atlas_mobile/core/ui/route_page.dart';
import 'package:atlas_mobile/core/voice/dictation.dart';
import 'package:atlas_mobile/core/voice/platform_speech.dart';
import 'package:atlas_mobile/core/voice/read_aloud.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_avatar.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';
import 'package:atlas_mobile/features/crew/command_id.dart';
import 'package:atlas_mobile/features/crew/chat/measured_height.dart';
import 'package:atlas_mobile/features/crew/chat/presence.dart';
import 'package:atlas_mobile/features/crew/chat/presence_row.dart';
import 'package:atlas_mobile/features/crew/people/people_provider.dart';
import 'package:atlas_mobile/features/crew/chat/approval_bubble.dart';
import 'package:atlas_mobile/features/crew/chat/attachments.dart';
import 'package:atlas_mobile/features/crew/chat/composer.dart';
import 'package:atlas_mobile/features/crew/crew_status.dart';
import 'package:atlas_mobile/features/crew/chat/glass.dart';
import 'package:atlas_mobile/features/crew/chat/read_aloud_toggle.dart';
import 'package:atlas_mobile/features/crew/chat/task_thread.dart';
import 'package:atlas_mobile/features/crew/chat/working_row.dart';
import 'package:atlas_mobile/features/crew/chat_motion.dart';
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
import 'package:atlas_mobile/core/ui/skeleton.dart';

class CrewmateChatScreen extends ConsumerStatefulWidget {
  const CrewmateChatScreen({
    super.key,
    required this.device,
    required this.crewmateId,
    this.scrollToTaskId,
  });

  final MacDevice device;
  final String crewmateId;

  /// When set, the screen scrolls to this task id after the first frame.
  final String? scrollToTaskId;

  @override
  ConsumerState<CrewmateChatScreen> createState() => _CrewmateChatScreenState();
}

class _CrewmateChatScreenState extends ConsumerState<CrewmateChatScreen> {
  /// The composer's height as laid out, safe area and all: at the largest text sizes it is more than twice its usual 68 dp.
  double? _composerHeight;

  /// The header's row: back, who you talk to, stop (below the status bar).
  static const _headerRow = 64.0;

  /// The row under it: the crewmate's permission mode, one tap from changing it.
  static const _modeRow = 48.0;

  /// The header's two rows at the text size of the phone: never less than the rows above, and tall enough for the pills'
  /// own text (Dynamic Type's accessibility sizes), or the name and the mode are cut off. Sizes the thread clears too.
  static ({double header, double mode}) _rows(BuildContext context) {
    final text = MediaQuery.textScalerOf(context);
    return (
      // The name pill: a line of the title, its padding, and the row's own.
      header: math.max(_headerRow, text.scale(24) + Space.xs * 2 + Space.md),
      // The mode pill: a line of body text and its padding.
      mode: math.max(_modeRow, text.scale(20) + Space.sm * 2),
    );
  }

  final _msg = TextEditingController();

  /// This phone's chat, said to hostd while it is open, and who else is in it (#1316).
  late final ChatPresence _presence;
  List<Here> _here = const [];
  bool _sending = false;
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

  /// Where the reader is above the end of the thread, and the thread as they left it.
  late final _reader = ChatReader<List<CrewmateTask>>(
    onChanged: () => setState(() {}),
  );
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
  void initState() {
    super.initState();
    _life = AppLifecycleListener(
      onHide: () => ref.read(crewRunProvider(widget.device).notifier).leave(),
      onShow: () {
        final thread = ref.read(
          crewmateTasksProvider((widget.device, widget.crewmateId)),
        );
        for (final t in thread.value ?? const <CrewmateTask>[]) {
          if (t.state != 'running') continue;
          unawaited(
            ref
                .read(crewRunProvider(widget.device).notifier)
                .comeBack(widget.crewmateId, t.id),
          );
        }
      },
    );
    // A thread this phone already read is on screen at once, and is read again behind it.
    final thread = crewmateTasksProvider((widget.device, widget.crewmateId));
    if (ref.read(thread.exists)) ref.invalidate(thread);
    // A reply that finishes while this chat is open is read aloud (when the switch is on). A thread that is being
    // read again is skipped: the cached copy shown meanwhile must not become "the history" the new one is
    // compared with.
    ref.listenManual(thread, fireImmediately: true, (_, next) {
      if (next.isLoading || !next.hasValue) return;
      final text = _spokenReplies.observe(next.requireValue);
      if (text.isNotEmpty && ref.read(readAloudProvider)) _speak(text);
    });
    _presence = ChatPresence(
      crewmateId: widget.crewmateId,
      call: (args) async {
        final mux = await requireMuxOf(ref, widget.device);
        final resp = await mux.call('crew_presence_set', args);
        if (resp['ok'] != true) {
          throw StateError(replyError(resp));
        }
        return (resp['data'] as Map?)?.cast<String, dynamic>() ?? const {};
      },
      onPeople: (people) {
        if (mounted) setState(() => _here = people);
      },
    );
    // Only a server with several people has anyone to show: one person's chat tells hostd nothing.
    ref.listenManual(crewPeopleProvider(widget.device), fireImmediately: true, (
      _,
      next,
    ) {
      if (next.value?.shared == true) _presence.open();
    });
    _msg.addListener(
      () => _msg.text.trim().isEmpty
          ? _presence.stoppedTyping()
          : _presence.typing(),
    );
    if (widget.scrollToTaskId != null) {
      WidgetsBinding.instance.addPostFrameCallback(
        (_) => _scrollToTask(widget.scrollToTaskId!),
      );
    }
  }

  @override
  void deactivate() {
    if (ref.read(crewRunProvider(widget.device).exists)) {
      ref.read(crewRunProvider(widget.device).notifier).leave();
    }
    super.deactivate();
  }

  @override
  void dispose() {
    _life.dispose();
    _arrivedTimer?.cancel();
    _presence.close();
    _msg.dispose();
    _reader.dispose();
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

  /// Sends the composer's text with its [images]. [dictated]: some of the text was spoken, so hostd tells the agent
  /// to expect homophones. `true` when the crew server took the task (the composer then lets the images go);
  /// `false` keeps text and images for another try, with the server's reason on screen.
  Future<bool> _send(
    List<PendingImage> images,
    bool dictated,
    bool readOnly,
  ) async {
    final text = _msg.text.trim();
    if (text.isEmpty) return false;
    final sent = await _post(text, images, dictated, readOnly);
    if (sent && mounted) _msg.clear();
    return sent;
  }

  /// A read-only task's card: the same request as a new task that may change things, with the images the owner sent. Never the
  /// old task upgraded: it is a new one, and the owner pressed the button.
  Future<void> _runAgain(CrewmateTask t) async {
    final images = <PendingImage>[];
    try {
      final mux = await requireMuxOf(ref, widget.device);
      for (final a in t.ownerImages) {
        final got = await fetchAttachment(
          mux.call,
          crewmateId: widget.crewmateId,
          taskId: t.id,
          name: a.name,
        );
        images.add(
          PendingImage(name: a.name, mime: got.mime, bytes: got.bytes),
        );
      }
    } on StateError catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(problemSnackBar(e));
      }
      return;
    } on DeviceUnavailable catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text(e.message)));
      }
      return;
    }
    await _post(t.prompt, images, false, false);
  }

  /// One send of [text] as a task; `true` when the crew server took it.
  Future<bool> _post(
    String text,
    List<PendingImage> images,
    bool dictated,
    bool readOnly,
  ) async {
    final l = context.l10n;
    setState(() => _sending = true);
    Object? failure;
    try {
      // Held while the server is being updated: the daemon going down takes nothing new.
      await ref.read(crewUpdatingProvider(widget.device).notifier).whenBack();
      final mux = await requireMuxOf(ref, widget.device);
      final attachments = await toSent(
        images,
        mux.call,
        () => '${DateTime.now().microsecondsSinceEpoch}-${images.length}-up',
        crewmateId: widget.crewmateId,
      );
      // The same words sent again after a failure are the same action: hostd answers with the first task.
      final resp = await withCommandId(
        'task:${widget.crewmateId}:$dictated:$readOnly:$text',
        (commandId) => mux.call('crewmate_task', {
          'id': widget.crewmateId,
          'prompt': text,
          'source': 'mobile',
          if (dictated) 'dictated': true,
          if (readOnly) 'read_only': true,
          if (attachments.isNotEmpty) 'attachments': attachments,
          'command_id': commandId,
        }),
      );
      if (resp['ok'] != true) {
        // An archived crewmate refuses with a code the app words itself; anything else is the server's text.
        final refusal = HostRefusal.fromReply(resp);
        failure = refusal.code == crewmateArchived
            ? crewmateRefusal(l, refusal)
            : refusal;
      }
    } on StateError catch (e) {
      failure = e;
    } on DeviceUnavailable catch (e) {
      failure = e.message;
    }
    if (!mounted) return failure == null;
    setState(() {
      _sending = false;
      if (failure == null) {
        ref.invalidate(
          crewmateTasksProvider((widget.device, widget.crewmateId)),
        );
      }
    });
    if (failure != null) {
      ScaffoldMessenger.of(context)
          .showSnackBar(problemSnackBar(failure, computer: widget.device.name));
    }
    return failure == null;
  }

  /// The answer to a pending tool approval (Allow once, Allow for this task, Deny, with a comment). Offline, or
  /// when hostd refuses, the approval stays pending and this says why.
  Future<void> _approve(CrewmatePendingApproval pa, ApprovalDecision d) async {
    _mine.add(pa.req);
    try {
      await answerApproval(
        ref,
        widget.device,
        pa,
        d.allow,
        scope: d.scope,
        comment: d.comment,
      );
    } catch (e) {
      _mine.remove(pa.req);
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(problemSnackBar(approvalFailure(context.l10n, e)));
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
        ref,
        widget.device,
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
    final speech = ref.read(speechControllerProvider);
    await ref.read(readAloudProvider.notifier).set(on);
    if (!on) {
      await speech.stop();
      return;
    }
    if (crewmate == null || crewmate.spokenReplies) return;
    try {
      final mux = await requireMuxOf(ref, widget.device);
      final resp = await mux.call('crewmate_update', {
        'id': widget.crewmateId,
        'spoken_replies': true,
      });
      if (resp['ok'] != true) {
        throw StateError(replyError(resp));
      }
      ref.invalidate(crewProvider(widget.device));
    } on Object catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          problemSnackBar(
            explained(
              context.l10n,
              e,
              context.l10n.mobile_voice_read_aloud_flag_failed,
            ),
          ),
        );
      }
    }
  }

  /// Reads [text] in the app's language.
  void _speak(String text) {
    final tag = dictationLocaleTag(Localizations.localeOf(context));
    unawaited(ref.read(speechControllerProvider).speak(text, tag));
  }

  Future<void> _cancel(String taskId) async {
    HapticFeedback.mediumImpact();
    final Multiplexer mux;
    try {
      mux = await requireMuxOf(ref, widget.device);
    } on DeviceUnavailable catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text(e.message)));
      }
      return;
    }
    await withCommandId(
      'cancel:${widget.crewmateId}:$taskId',
      (commandId) => mux.call('crewmate_cancel', {
        'id': widget.crewmateId,
        'task': taskId,
        'command_id': commandId,
      }),
    );
    ref.invalidate(crewmateTasksProvider((widget.device, widget.crewmateId)));
  }

  void _openProfile(CrewmateEntry crewmate, String hostName) {
    pushScreen<void>(
      context,
      CrewmateProfileScreen(
        device: widget.device,
        crewmateId: widget.crewmateId,
      ),
    );
  }

  /// Any tap, anywhere, silences the voice that reads replies; the tap itself still does what it was for.
  @override
  Widget build(BuildContext context) => Listener(
    behavior: HitTestBehavior.translucent,
    onPointerDown: (_) => unawaited(ref.read(speechControllerProvider).stop()),
    child: _chat(context),
  );

  Widget _chat(BuildContext context) {
    final c = AtlasColors.of(context);

    // Task pushes are handled by crewmateTasksProvider itself (isTaskPushFor); an answered
    // approval changes the crewmate row (its pending approval), so the list reloads.
    ref.listen(devicePushEventsProvider(widget.device), (_, next) {
      next.whenData((ev) {
        final here = presencePush(ev, widget.crewmateId);
        if (here != null) setState(() => _here = here);
        if (ev['ev'] == 'agent_approval_done') {
          ref.invalidate(crewProvider(widget.device));
          final answered = ApprovalAnswered.tryParse(ev);
          final held = answered == null ? null : _held[answered.req];
          final task = held?.taskId;
          if (answered != null &&
              held != null &&
              task != null &&
              !_mine.contains(answered.req)) {
            setState(() => _answeredBy[task] = (held, answered));
          }
        }
      });
    });

    final people = ref.watch(crewPeopleProvider(widget.device)).value;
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
        ref.watch(crewVoiceProvider(widget.device)).value?.enabled ?? false;

    final crewData = ref.watch(crewProvider(widget.device)).value;
    final crewmate = crewData?.crewmates
        .where((b) => b.id == widget.crewmateId)
        .firstOrNull;
    final tasksAsync = ref.watch(
      crewmateTasksProvider((widget.device, widget.crewmateId)),
    );
    // `value` keeps the last answer while the thread reloads or fails to refresh: the history stays, under the
    // offline strip. Without one yet it is a spinner or an error, never "Say hi".
    final tasks = tasksAsync.value ?? const <CrewmateTask>[];
    final loadingTasks = tasksAsync.isLoading && !tasksAsync.hasValue;
    if (tasksAsync.hasValue) _noteArrivals(tasks);
    final tasksError = tasksAsync.hasValue ? null : tasksAsync.error;
    // What the list draws: the thread as the reader left it while they are above its end.
    final shown = _reader.view(tasks, tasks.length);
    final online =
        ref.watch(connectionNotifierProvider(widget.device)).value != null;
    final pa = crewmate?.pendingApproval;
    if (pa != null) _held[pa.req] = pa;
    final queued = crewmate?.queued ?? 0;

    // Derive approval task id from pane key.
    String? approvalTaskId;
    if (pa != null) {
      final parts = pa.paneKey.split(':');
      if (parts.length >= 3) approvalTaskId = parts[2];
    }

    final crewmateName = crewmate?.name ?? '';
    final hostName = crewData?.hostName ?? widget.device.name;
    final rows = _rows(context);
    final chrome = rows.header + rows.mode;

    final state = CrewState.of(crewmate?.state ?? 'idle', online: online);
    final running = tasks.where((t) => t.state == 'running').firstOrNull;
    // A run drawn in words has its own live row: one, not two.
    final saysItself =
        running != null &&
        ref.watch(
          crewRunProvider(widget.device)
              .select((m) => m[running.id]?.rich ?? false),
        );
    return Scaffold(
      backgroundColor: c.ground,
      extendBodyBehindAppBar: true,
      appBar: PreferredSize(
        preferredSize: Size.fromHeight(chrome),
        // The thread scrolls under the header: its own ground, from the very top (the status bar included).
        child: Stack(
          fit: StackFit.expand,
          children: [
            const GlassHeaderGround(),
            SafeArea(
              bottom: false,
              child: Column(
                children: [
                  SizedBox(
                    height: rows.header,
                    child: Padding(
                      padding: const EdgeInsets.fromLTRB(
                        Space.md,
                        Space.sm,
                        Space.md,
                        0,
                      ),
                      child: Row(
                        children: [
                          GlassRoundButton(
                            icon: Icons.arrow_back_ios_new_rounded,
                            label: context.l10n.common_action_back,
                            onTap: () => Navigator.of(context).maybePop(),
                          ),
                          const Spacer(),
                          // Who you are talking to: face and name in one floating pill.
                          Semantics(
                            button: true,
                            label: switch (state) {
                              CrewState.working =>
                                context.l10n
                                    .mobile_crew_chat_header_state_working(
                                      crewmateName,
                                    ),
                              CrewState.needsYou =>
                                context.l10n
                                    .mobile_crew_chat_header_state_needs_you(
                                      crewmateName,
                                    ),
                              CrewState.offline =>
                                context.l10n
                                    .mobile_crew_chat_header_state_offline(
                                      crewmateName,
                                    ),
                              CrewState.idle =>
                                context.l10n.mobile_crew_chat_header_state_idle(
                                  crewmateName,
                                ),
                            },
                            child: Pressable(
                              onTap: crewmate != null
                                  ? () => _openProfile(crewmate, hostName)
                                  : null,
                              child: GlassPill(
                                padding: const EdgeInsets.fromLTRB(
                                  Space.sm,
                                  Space.xs,
                                  Space.lg,
                                  Space.xs,
                                ),
                                child: Row(
                                  mainAxisSize: MainAxisSize.min,
                                  children: [
                                    Crewmate(
                                      seed: widget.crewmateId,
                                      look: crewmate?.look,
                                      state: state,
                                      size: 34,
                                    ),
                                    const SizedBox(width: Space.md),
                                    ConstrainedBox(
                                      constraints: const BoxConstraints(
                                        maxWidth: 170,
                                      ),
                                      child: Text(
                                        crewmateName,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: Theme.of(context)
                                            .textTheme
                                            .titleMedium!
                                            .copyWith(
                                              fontWeight: FontWeight.w600,
                                              color: c.text,
                                            ),
                                      ),
                                    ),
                                  ],
                                ),
                              ),
                            ),
                          ),
                          const Spacer(),
                          // While it works: stop it. Otherwise nothing; the pill opens the profile.
                          AnimatedSwitcher(
                            duration: Motion.normal,
                            transitionBuilder: (child, a) => ScaleTransition(
                              scale: a,
                              child: FadeTransition(opacity: a, child: child),
                            ),
                            child: running != null
                                ? GlassRoundButton(
                                    key: const ValueKey('stop'),
                                    icon: Icons.stop_rounded,
                                    label: context.l10n
                                        .mobile_crew_chat_header_stop(
                                          crewmateName,
                                        ),
                                    onTap: () => _cancel(running.id),
                                  )
                                : const SizedBox.square(
                                    key: ValueKey('none'),
                                    dimension: 48,
                                  ),
                          ),
                        ],
                      ),
                    ),
                  ),
                  SizedBox(
                    height: rows.mode,
                    child: crewmate == null
                        ? null
                        : Stack(
                            children: [
                              Center(
                                child: ModeButton(
                                  crewmate: crewmate,
                                  onTap: () => showModeSheet(
                                    context,
                                    device: widget.device,
                                    crewmateId: widget.crewmateId,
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
                                    onChanged: (v) =>
                                        _setReadAloud(v, crewmate),
                                  ),
                                ),
                            ],
                          ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
      body: Stack(
        children: [
          // ── message list ───────────────────────────────────────────────
          Positioned.fill(
            child: tasks.isEmpty && loadingTasks
                ? const ListSkeleton()
                : tasks.isEmpty && tasksError != null
                ? AsyncView<void>(
                    value: AsyncError<void>(tasksError, StackTrace.empty),
                    data: (_) => const SizedBox.shrink(),
                    errorTitle: context
                        .l10n
                        .mobile_crew_chat_crewmate_chat_screen_couldn_t_read_thread,
                    onRetry: () => ref.invalidate(
                      crewmateTasksProvider((widget.device, widget.crewmateId)),
                    ),
                  )
                : tasks.isEmpty
                ? EmptyState(
                    icon: Crewmate(
                      seed: widget.crewmateId,
                      look: crewmate?.look,
                      state: state,
                      size: 96,
                    ),
                    title: crewmateName.isEmpty
                        ? context.l10n.mobile_crew_chat_empty_title_new
                        : context.l10n.mobile_crew_chat_empty_title(
                            crewmateName,
                          ),
                    message: context.l10n.mobile_crew_chat_empty_message,
                  )
                : ListView.builder(
                    reverse: true,
                    controller: _reader.scroll,
                    physics: const BouncingScrollPhysics(
                      parent: AlwaysScrollableScrollPhysics(),
                    ),
                    padding: EdgeInsets.fromLTRB(
                      Space.md,
                      MediaQuery.paddingOf(context).top + chrome + Space.sm,

                      Space.md,
                      // Room for the composer floating over the end of the thread.
                      // The working row's height is always reserved: it shows up and goes away without the
                      // thread moving under the reader.
                      Space.sm +
                          (_composerHeight ??
                              68 + MediaQuery.paddingOf(context).bottom) +
                          workingRowHeight(context) +
                          ((people?.shared ?? false)
                              ? presenceRowHeight(context)
                              : 0),
                    ),
                    itemCount: shown.length,
                    itemBuilder: (_, i) {
                      final task = shown[i];
                      final key = _taskKeys.putIfAbsent(task.id, GlobalKey.new);
                      final isApprovalTask =
                          approvalTaskId != null &&
                          task.id == approvalTaskId &&
                          pa != null;
                      // Newest first: a day's label goes above its oldest message.
                      final day =
                          i == shown.length - 1 ||
                          crewDayOf(task.ts) != crewDayOf(shown[i + 1].ts);
                      return CrewmateTaskPair(
                        key: key,
                        task: task,
                        enter: _arriving.contains(task.id),
                        day: day
                            ? crewDayLabel(
                                context.l10n,
                                task.ts,
                                DateTime.now(),
                              )
                            : null,
                        crewmateId: widget.crewmateId,
                        device: widget.device,
                        look: crewmate?.look,
                        pendingApproval: isApprovalTask ? pa : null,
                        answeredApproval: _answeredBy[task.id],
                        expanded: _expanded.contains(task.id),
                        onToggle: () => setState(() {
                          _expanded.contains(task.id)
                              ? _expanded.remove(task.id)
                              : _expanded.add(task.id);
                        }),
                        crewmateName: crewmateName,
                        recent: i < 5,
                        crewmates: crewData?.crewmates ?? const [],
                        onRunAgain: (t) => _runAgain(t),
                        people: people,
                        onAnswer: isApprovalTask
                            ? (d) => _approve(pa, d)
                            : null,
                        loadInput: (pane, req) =>
                            loadApprovalInput(ref, widget.device, pane, req),
                        voiceAnswer: isApprovalTask && voiceOn
                            ? (words, lang) => _byVoice(pa, words, lang)
                            : null,
                      );
                    },
                  ),
          ),

          // The computer's state under the header, over the thread: it comes and goes without moving it.
          Positioned(
            top: MediaQuery.paddingOf(context).top + chrome,
            left: 0,
            right: 0,
            child: ColoredBox(
              color: c.ground,
              child: Column(
                children: [
                  ProtocolBanner(devices: [widget.device]),
                  if (ref.watch(crewUpdatingProvider(widget.device)))
                    Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: Space.lg,
                        vertical: Space.sm,
                      ),
                      child: Text(
                        // A message held for the server says what it waits for.
                        _sending
                            ? context.l10n.mobile_crew_status_waits_update(
                                widget.device.name,
                              )
                            : context.l10n.mobile_crew_status_updating(
                                widget.device.name,
                              ),
                        style: Theme.of(context).textTheme.bodySmall!
                            .copyWith(color: c.muted),
                      ),
                    )
                  else
                    OfflineStrip(
                      device: widget.device,
                      suffix: context
                          .l10n
                          .mobile_crew_chat_crewmate_chat_screen_history_shown,
                    ),
                ],
              ),
            ),
          ),

          // The composer floats over the thread, no band of its own: the
          // messages scroll on behind it.
          Positioned(
            left: 0,
            right: 0,
            bottom: 0,
            // Opaque from the first row down: a message scrolled under the working row or the read-only switch would
            // print its words between theirs. Only the strip above fades, so the thread ends softly instead of cut.
            child: Stack(
              clipBehavior: Clip.none,
              children: [
                Positioned(
                  top: -Space.lg,
                  left: 0,
                  right: 0,
                  height: Space.lg,
                  child: IgnorePointer(
                    child: DecoratedBox(
                      decoration: BoxDecoration(
                        gradient: LinearGradient(
                          begin: Alignment.topCenter,
                          end: Alignment.bottomCenter,
                          colors: [c.ground.withValues(alpha: 0), c.ground],
                        ),
                      ),
                    ),
                  ),
                ),
                ColoredBox(
                  color: c.ground,
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      if (_reader.hasNew)
                        Padding(
                          padding: const EdgeInsets.only(bottom: Space.sm),
                          child: NewActivityButton(
                            onPressed: _reader.jumpToEnd,
                          ),
                        ),
                      // ── global approval banner (if not matched to a task) ──────────
                      if (pa != null && approvalTaskId == null)
                        Padding(
                          padding: const EdgeInsets.symmetric(
                            horizontal: Space.md,
                          ),
                          child: CrewmateApprovalBubble(
                            look: crewmate?.look,
                            approval: pa,
                            crewmateName: crewmateName,
                            onAnswer: (d) => _approve(pa, d),
                            loadInput: (pane, req) => loadApprovalInput(
                              ref,
                              widget.device,
                              pane,
                              req,
                            ),
                            voiceAnswer: voiceOn
                                ? (words, lang) => _byVoice(pa, words, lang)
                                : null,
                          ),
                        ),

                      if (people?.shared ?? false)
                        PresenceRow(
                          others: othersOf(_here, people!.me),
                          people: people,
                        ),
                      AnimatedSwitcher(
                        duration: Motion.normal,
                        transitionBuilder: (child, a) => SizeTransition(
                          sizeFactor: a,
                          alignment: Alignment.bottomCenter,
                          child: FadeTransition(opacity: a, child: child),
                        ),
                        child:
                            crewmate != null && running != null && !saysItself
                            ? CrewmateWorkingRow(
                                key: const ValueKey('typing'),
                                crewmate: crewmate,
                                since: running.startedAt,
                              )
                            : const SizedBox(
                                key: ValueKey('idle'),
                                width: double.infinity,
                              ),
                      ),

                      // Not the red dot of a live microphone: a speaker, while a reply is being read.
                      SpeakingIndicator(speech: speech),

                      // ── composer ──────────────────────────────────────────────────
                      MeasuredHeight(
                        onHeight: (h) => setState(() => _composerHeight = h),
                        child: ChatComposer(
                          controller: _msg,
                          sending: _sending,
                          online: online,
                          queued: queued,
                          voice: voiceOn,
                          enabled: !(crewmate?.isArchived ?? false),
                          hint: switch (crewmate?.status) {
                            'archived' =>
                              context.l10n.mobile_crew_status_composer_archived,
                            'paused' =>
                              context.l10n.mobile_crew_status_composer_paused,
                            _ => null,
                          },
                          onSend: _send,
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
