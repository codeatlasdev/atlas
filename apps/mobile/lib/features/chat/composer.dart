/// The chat's composer: a floating pill whose send dot buds out of its right end once there is text.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/semantics.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/explained.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/text_scale.dart';
import 'package:atlas_mobile/core/voice/dictation.dart';
import 'package:atlas_mobile/core/voice/dictation_controller.dart';
import 'package:atlas_mobile/core/voice/platform_dictation.dart';
import 'package:atlas_mobile/core/voice/platform_speech.dart';
import 'package:atlas_mobile/core/voice/speech.dart';
import 'package:atlas_mobile/features/chat/attach.dart';
import 'package:atlas_mobile/features/chat/outbox.dart';
import 'package:atlas_mobile/features/chat/source.dart';
import 'package:atlas_mobile/features/crew/chat/attachments.dart';
import 'package:atlas_mobile/features/crew/chat/dictation_bar.dart';
import 'package:atlas_mobile/features/crew/chat/dictation_flow.dart';
import 'package:atlas_mobile/features/crew/chat/glass.dart';
import 'package:atlas_mobile/features/crew/chat/image_source.dart';
import 'package:atlas_mobile/features/crew/chat_motion.dart';

// ── Composer: a floating pill, like the desktop's ────────────────────────────

class ChatComposer extends ConsumerStatefulWidget {
  const ChatComposer({
    super.key,
    required this.controller,
    required this.spec,
    required this.online,
    required this.chat,
    required this.onSend,
  });

  final TextEditingController controller;

  /// What this conversation offers.
  final ComposerSpec spec;
  final bool online;

  /// Whose draft this is.
  final ChatKey chat;

  /// Takes the words and the attachments; they are the outbox's from here on.
  final void Function(
    String text,
    List<Attachment> files, {
    required bool dictated,
    required bool readOnly,
  })
  onSend;

  @override
  ConsumerState<ChatComposer> createState() => _ChatComposerState();
}

class _ChatComposerState extends ConsumerState<ChatComposer>
    with WidgetsBindingObserver {
  List<Attachment> _files = [];
  late final Outbox _outbox = ref.read(outboxProvider.notifier);

  /// The chat whose draft is in the field.
  ChatKey? _draftOf;
  Object? _error;

  late final DictationController _dictation = DictationController(
    ref.read(dictationProvider),
  );
  StreamSubscription<DictationNote>? _notes;

  /// The app's voice, kept: `ref` must not be read once the widget is going away.
  late final SpeechController _speech;

  /// The message as it was when dictation started: the words are drawn into it, and the X puts it back.
  TextEditingValue _draft = TextEditingValue.empty;

  /// Any of the message was dictated; hostd gets `dictated: true` with the task.
  bool _dictated = false;

  /// The next message only looks (`crewmate_task {read_only}`); back off after a send, so a task that may change things is
  /// always the one you meant.
  bool _readOnly = false;

  /// The tap on the mic is being answered (support, permissions, opt-in): a second tap does nothing.
  bool _preparing = false;
  DictationFailure? _shownFailure;
  bool _shownNothing = false;

  /// The announcement for a screen reader that has no announce event (the live region says it instead).
  String _live = '';

  /// The app left the foreground while dictating: said when it comes back, a screen reader cannot hear it before.
  bool _backgroundedWhileListening = false;

  @override
  void initState() {
    super.initState();
    _speech = ref.read(speechControllerProvider);
    WidgetsBinding.instance.addObserver(this);
    _dictation.addListener(_onDictation);
    _notes = _dictation.notes.listen(_onNote);
    controller.addListener(_forgetDictated);
    controller.addListener(_keepDraft);
    unawaited(_restore());
  }

  /// What was typed and attached here before, once the outbox is read.
  Future<void> _restore() async {
    final chat = widget.chat;
    await _outbox.ready;
    if (!mounted || chat != widget.chat) return;
    final draft = _outbox.draft(chat);
    if (controller.text.isEmpty) controller.text = draft.text;
    setState(() => _files = [...draft.files]);
    _draftOf = chat;
  }

  void _keepDraft() {
    final chat = _draftOf;
    // While dictating the field shows words that are not the person's yet.
    if (chat == null || _dictation.active) return;
    _outbox.saveDraft(chat, Draft(text: controller.text, files: [..._files]));
  }

  @override
  void didUpdateWidget(ChatComposer old) {
    super.didUpdateWidget(old);
    if (old.controller != widget.controller) {
      old.controller.removeListener(_forgetDictated);
      widget.controller.addListener(_forgetDictated);
    }
    if (old.chat != widget.chat) {
      _draftOf = null;
      _files = [];
      unawaited(_restore());
    }
    // The crew switched voice off while the mic was live: it must not keep listening to a hidden control.
    if (old.spec.voice && !widget.spec.voice) _dictation.discard();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    controller.removeListener(_forgetDictated);
    controller.removeListener(_keepDraft);
    _notes?.cancel();
    _dictation.removeListener(_onDictation);
    _dictation.dispose();
    _speech.releaseMic(this);
    super.dispose();
  }

  /// An empty message has nothing dictated in it.
  void _forgetDictated() {
    if (_dictated && controller.text.isEmpty && !_dictation.active) {
      _dictated = false;
    }
  }

  /// The microphone is released the moment the app is not on screen (`inactive` is only a system prompt or the
  /// control center: it keeps going); what was said waits for the check or the X.
  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    switch (state) {
      case AppLifecycleState.hidden ||
          AppLifecycleState.paused ||
          AppLifecycleState.detached:
        _dictation.background();
      case AppLifecycleState.resumed:
        if (_backgroundedWhileListening) {
          _backgroundedWhileListening = false;
          _say(context.l10n.mobile_voice_announce_background);
        }
      case AppLifecycleState.inactive:
        break;
    }
  }

  /// What the session reports, said to a screen reader; failures and "nothing heard" also show as the line above
  /// the field.
  void _onDictation() {
    final l = context.l10n;
    final failure = _dictation.failure;
    final nothing = _dictation.nothingHeard;
    if (failure != null && failure != _shownFailure) {
      _error = dictationFailureText(l, failure);
    } else if (nothing && !_shownNothing) {
      _error = l.mobile_voice_nothing_heard;
    }
    _shownFailure = failure;
    _shownNothing = nothing;
    // The microphone is closed for good: the voice may read again.
    if (!_dictation.active && !_preparing) {
      _speech.releaseMic(this);
    }
    if (mounted) setState(() {});
  }

  void _onNote(DictationNote note) {
    final l = context.l10n;
    switch (note) {
      case DictationNote.started:
        _say(l.mobile_voice_announce_started);
      case DictationNote.stopped:
        _say(l.mobile_voice_announce_stopped);
      case DictationNote.discarded:
        _say(l.mobile_voice_announce_discarded);
      case DictationNote.capReached:
        _say(l.mobile_voice_announce_cap);
      case DictationNote.backgrounded:
        _backgroundedWhileListening = true;
    }
  }

  void _say(String message) {
    if (!mounted) return;
    if (MediaQuery.maybeSupportsAnnounceOf(context) ?? false) {
      SemanticsService.sendAnnouncement(
        View.of(context),
        message,
        Directionality.of(context),
      );
    } else {
      setState(() => _live = message);
    }
  }

  /// The mic: what this phone can do for the app's language, the permissions in context, then the session. The
  /// voice that reads replies goes quiet at once, on the tap, and stays quiet while the microphone is open.
  Future<void> _dictate() async {
    if (_preparing || _dictation.active) return;
    final speech = _speech;
    if (!speech.claimMic(this)) return;
    _preparing = true;
    try {
      final plan = await prepareDictation(context, ref);
      if (plan == null || !mounted) return;
      setState(() => _error = null);
      _draft = controller.value;
      await _dictation.begin(localeTag: plan.tag, engine: plan.engine);
    } finally {
      _preparing = false;
      if (!_dictation.active) speech.releaseMic(this);
    }
  }

  /// The check: ends the recognizer if it still listens, then puts the words at the cursor (or over the
  /// selection) of the message as it was. Never sends.
  Future<void> _insertDictation() async {
    final words = _dictation.phase == DictationPhase.listening
        ? await _dictation.finish()
        : _dictation.take();
    if (!mounted || words.isEmpty) return;
    controller.value = insertDictation(_draft, words);
    setState(() => _dictated = true);
    _say(context.l10n.mobile_voice_announce_inserted);
  }

  /// The X: the message goes back as it was and nothing of the words stays.
  Future<void> _discardDictation() async {
    await _dictation.discard();
    if (!mounted) return;
    controller.value = _draft;
  }

  TextEditingController get controller => widget.controller;
  ComposerSpec get spec => widget.spec;
  bool get online => widget.online;

  void _fail(Object message) => setState(() => _error = message);

  Future<void> _attach() async {
    final source = await askAttachSource(
      context,
      photos: spec.photos,
      files: spec.files,
      maxPictures: spec.maxPictures,
      note: spec.attachNote,
    );
    if (source == null || !mounted) return;
    await _outbox.ready;
    if (!mounted) return;
    final l = context.l10n;
    final intake = AttachIntake(
      l,
      _outbox,
      _files,
      maxPictures: spec.maxPictures,
    );
    try {
      switch (source) {
        case AttachSource.camera || AttachSource.gallery:
          final got = await pickPhotos(
            context,
            ref,
            source == AttachSource.camera
                ? PhotoSource.camera
                : PhotoSource.gallery,
          );
          if (!mounted || got == null) return;
          intake.pictures(got);
        case AttachSource.files:
          intake.files(await ref.read(attachPortProvider).files());
        case AttachSource.paste:
          final bytes = await ref.read(attachPortProvider).pasteImage();
          if (bytes == null) {
            if (mounted) _fail(l.mobile_chat_attach_nothing_to_paste);
            return;
          }
          intake.pictures([PickedImage(name: '', bytes: bytes)]);
      }
    } on Object catch (e) {
      // No camera, or a picker that failed: say so, never a silent nothing.
      if (mounted) {
        _fail(
          Explained(
            l.mobile_crew_chat_composer_picker_failed(switch (source) {
              AttachSource.camera => l.mobile_crew_chat_composer_source_camera,
              AttachSource.gallery =>
                l.mobile_crew_chat_composer_source_library,
              AttachSource.files => l.mobile_chat_attach_file,
              AttachSource.paste => l.mobile_chat_attach_paste,
            }, l.mobile_problem_no_words),
            '$e',
          ),
        );
      }
      return;
    }
    if (!mounted) return;
    setState(() => _error = intake.error);
    _keepDraft();
  }

  void _remove(Attachment a) {
    setState(() => _files.remove(a));
    _outbox.forget(a);
    _keepDraft();
  }

  void _send() {
    final files = [..._files];
    final text = controller.text.trim();
    if (text.isEmpty && files.isEmpty) return;
    final dictated = _dictated;
    final readOnly = _readOnly;
    setState(() {
      _files = [];
      _error = null;
      _dictated = false;
      _readOnly = false;
    });
    controller.clear();
    _keepDraft();
    widget.onSend(text, files, dictated: dictated, readOnly: readOnly);
  }

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return SafeArea(
      top: false,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(
          Space.md,
          Space.xs,
          Space.md,
          Space.sm,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (spec.note case final note?)
              Padding(
                padding: const EdgeInsets.only(
                  left: Space.lg,
                  bottom: Space.sm,
                ),
                child: Text(
                  note,
                  style: Theme.of(context).textTheme.bodySmall!
                      .copyWith(color: c.muted),
                ),
              ),
            if (_error != null)
              Padding(
                padding: const EdgeInsets.only(
                  left: Space.lg,
                  bottom: Space.sm,
                ),
                child: ProblemLine(
                  _error!,
                  style: Theme.of(context).textTheme.bodySmall!
                      .copyWith(color: c.error),
                ),
              ),
            if (spec.readOnlySwitch && spec.enabled && !_dictation.active)
              Padding(
                padding: const EdgeInsets.only(
                  left: Space.sm,
                  bottom: Space.sm,
                ),
                child: _ReadOnlySwitch(
                  on: _readOnly,
                  onChanged: (v) => setState(() => _readOnly = v),
                ),
              ),
            if (_files.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(bottom: Space.sm),
                child: SizedBox(
                  height: 64,
                  child: ListView.separated(
                    scrollDirection: Axis.horizontal,
                    padding: const EdgeInsets.symmetric(horizontal: 4),
                    itemCount: _files.length,
                    separatorBuilder: (_, _) => const SizedBox(width: Space.sm),
                    itemBuilder: (_, i) {
                      final file = _files[i];
                      return _PendingThumb(
                        key: ObjectKey(file),
                        file: file,
                        onRemove: () => _remove(file),
                      );
                    },
                  ),
                ),
              ),
            // For a screen reader with no announce event: the last thing dictation said, as a live region.
            if (_live.isNotEmpty)
              Semantics(
                liveRegion: true,
                label: _live,
                child: const SizedBox.shrink(),
              ),
            if (_dictation.active)
              DictationBar(
                controller: _dictation,
                draft: _draft,
                onInsert: _insertDictation,
                onDiscard: _discardDictation,
              )
            // The field keeps its shape; once there is text, the send dot detaches from
            // its right end and floats beside it (_SendSlot).
            else
              ValueListenableBuilder<TextEditingValue>(
                valueListenable: controller,
                builder: (_, value, _) {
                  final ready =
                      spec.enabled &&
                      (value.text.trim().isNotEmpty ||
                          !spec.needsText && _files.isNotEmpty);
                  final parts = <Widget>[
                    // Attach: pictures and files; what was picked waits above the field.
                    if (spec.photos || spec.files)
                      Padding(
                        padding: const EdgeInsets.only(right: Space.sm),
                        child: _Disabled(
                          off: !spec.enabled,
                          child: GlassRoundButton(
                            icon: spec.files
                                ? Icons.add_rounded
                                : Icons.add_photo_alternate_outlined,
                            label:
                                context.l10n.mobile_crew_chat_composer_attach,
                            onTap: _attach,
                          ),
                        ),
                      ),
                    // A command starts the message: once there are words the button gives the field its room.
                    if (spec.onCommands != null && value.text.isEmpty)
                      Padding(
                        padding: const EdgeInsets.only(right: Space.sm),
                        child: _Tip(
                          context
                              .l10n
                              .mobile_agents_chat_chat_composer_commands,
                          GlassRoundButton(
                            icon: Icons.code_rounded,
                            label: context
                                .l10n
                                .mobile_agents_chat_chat_composer_commands,
                            onTap: spec.onCommands!,
                          ),
                        ),
                      ),
                    Expanded(
                      child: GlassPill(
                        child: TextField(
                          controller: controller,
                          enabled: spec.enabled,
                          focusNode: spec.focus,
                          minLines: 1,
                          maxLines: 6,
                          cursorColor: c.text,
                          textCapitalization: TextCapitalization.sentences,
                          style: Theme.of(context).textTheme.titleMedium!
                              .copyWith(
                                color: c.text,
                                height: 1.35,
                                fontWeight: FontWeight.w400,
                              ),
                          decoration: InputDecoration(
                            hintText:
                                spec.hint ??
                                (online
                                    ? context
                                          .l10n
                                          .mobile_crew_chat_composer_hint
                                    : context
                                          .l10n
                                          .mobile_crew_chat_composer_hint_offline),
                            hintStyle: Theme.of(context).textTheme.titleMedium!
                                .copyWith(
                                  color: c.faint,
                                  fontWeight: FontWeight.w400,
                                ),
                            border: InputBorder.none,
                            isCollapsed: true,
                            // The app theme gives every field a filled box; the pill is it.
                            filled: false,
                            enabledBorder: InputBorder.none,
                            focusedBorder: InputBorder.none,
                            contentPadding: const EdgeInsets.fromLTRB(
                              22,
                              15,
                              22,
                              15,
                            ),
                          ),
                        ),
                      ),
                    ),
                    if (spec.voice)
                      Padding(
                        padding: const EdgeInsets.only(left: Space.sm),
                        child: _Disabled(
                          off: !spec.enabled,
                          child: GlassRoundButton(
                            icon: Icons.mic_none_rounded,
                            label: context.l10n.mobile_voice_dictate,
                            onTap: _dictate,
                          ),
                        ),
                      ),
                    _SendSlot(
                      shown: ready,
                      fieldColor: c.overlay.withValues(alpha: .82),
                      child: _Tip(
                        spec.steer
                            ? context
                                  .l10n
                                  .mobile_agents_chat_chat_composer_steer
                            : context
                                  .l10n
                                  .mobile_agents_chat_chat_composer_send_message,
                        Semantics(
                          button: true,
                          label: spec.steer
                              ? context
                                    .l10n
                                    .mobile_agents_chat_chat_composer_steer
                              : context.l10n.mobile_crew_chat_composer_send,
                          child: Pressable(
                            onTap: ready
                                ? () {
                                    HapticFeedback.lightImpact();
                                    _send();
                                  }
                                : null,
                            child: Container(
                              width: _SendSlot.dot,
                              height: _SendSlot.dot,
                              decoration: BoxDecoration(
                                color: c.accent,
                                shape: BoxShape.circle,
                              ),
                              alignment: Alignment.center,
                              child: Icon(
                                spec.steer
                                    ? Icons.send_rounded
                                    : Icons.arrow_upward_rounded,
                                size: 22,
                                color: c.onAccent,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                    if (spec.onStop case final stop?)
                      Padding(
                        padding: const EdgeInsets.only(left: Space.sm),
                        child: _Disabled(
                          off: spec.stopping,
                          child: _Tip(
                            context.l10n.mobile_projects_stack_stop,
                            GlassRoundButton(
                              icon: Icons.stop_rounded,
                              label: context.l10n.mobile_projects_stack_stop,
                              onTap: stop,
                            ),
                          ),
                        ),
                      ),
                  ];
                  // A small screen with large text: with three buttons beside it the field would be a few letters
                  // wide, so it takes a line of its own and they sit under it.
                  if (isNarrow(context) &&
                      (spec.onCommands != null || spec.onStop != null)) {
                    return Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Row(children: [parts.whereType<Expanded>().single]),
                        const SizedBox(height: Space.xs),
                        Row(
                          mainAxisAlignment: MainAxisAlignment.end,
                          children: [
                            for (final w in parts)
                              if (w is! Expanded) w,
                          ],
                        ),
                      ],
                    );
                  }
                  return Row(
                    crossAxisAlignment: CrossAxisAlignment.end,
                    children: parts,
                  );
                },
              ),
          ],
        ),
      ),
    );
  }
}

/// The chip above the field that makes the next message read-only: a switch, announced as one.
class _ReadOnlySwitch extends StatelessWidget {
  const _ReadOnlySwitch({required this.on, required this.onChanged});
  final bool on;
  final ValueChanged<bool> onChanged;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    return Semantics(
      toggled: on,
      hint: l.mobile_crew_chat_read_only_tip,
      label: l.mobile_crew_chat_read_only,
      excludeSemantics: true,
      child: FilterChip(
        key: const ValueKey('read-only-switch'),
        avatar: Icon(
          Icons.visibility_outlined,
          size: 16,
          color: on ? c.onAccent : c.muted,
        ),
        label: Text(
          l.mobile_crew_chat_read_only,
          style: Theme.of(context).textTheme.bodySmall!
              .copyWith(color: on ? c.onAccent : c.muted),
        ),
        selected: on,
        showCheckmark: false,
        selectedColor: c.accent,
        onSelected: onChanged,
        materialTapTargetSize: MaterialTapTargetSize.padded,
      ),
    );
  }
}

/// The name of a button, shown on a long press.
class _Tip extends StatelessWidget {
  const _Tip(this.message, this.child);
  final String message;
  final Widget child;

  @override
  Widget build(BuildContext context) => Tooltip(message: message, child: child);
}

/// [child] dimmed and untouchable while [off].
class _Disabled extends StatelessWidget {
  const _Disabled({required this.off, required this.child});
  final bool off;
  final Widget child;

  @override
  Widget build(BuildContext context) => IgnorePointer(
    ignoring: off,
    child: Opacity(opacity: off ? .4 : 1, child: child),
  );
}

/// One attachment above the field: a picture or a file's name, with a remove button.
class _PendingThumb extends StatelessWidget {
  const _PendingThumb({super.key, required this.file, required this.onRemove});
  final Attachment file;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return SizedBox(
      width: file.image ? 64 : 148,
      height: 64,
      child: Stack(
        children: [
          if (file.image)
            ClipRRect(
              borderRadius: BorderRadius.circular(12),
              child: Image.memory(
                file.bytes,
                width: 64,
                height: 64,
                cacheWidth: 192,
                fit: BoxFit.cover,
                // A truncated file passes the signature check; it must not break the composer.
                errorBuilder: (_, _, _) => Container(
                  width: 64,
                  height: 64,
                  color: c.overlay,
                  child: Icon(Icons.broken_image_outlined, color: c.faint),
                ),
              ),
            )
          else
            Container(
              padding: const EdgeInsets.fromLTRB(Space.sm, Space.sm, 28, 0),
              alignment: Alignment.topLeft,
              decoration: BoxDecoration(
                color: c.overlay,
                borderRadius: BorderRadius.circular(12),
                border: Border.all(color: c.border),
              ),
              child: Text(
                file.name,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: Theme.of(context).textTheme.bodySmall,
              ),
            ),
          // Inside the thumbnail, never poking out of the list: a badge half outside its slot lost half its
          // taps. A 32 px target around the 24 px dot.
          Positioned(
            top: 0,
            right: 0,
            child: Semantics(
              container: true,
              button: true,
              label: context.l10n.mobile_crew_chat_remove_image(file.name),
              child: Pressable(
                onTap: onRemove,
                child: SizedBox.square(
                  dimension: 32,
                  child: Center(
                    child: Container(
                      width: 24,
                      height: 24,
                      decoration: BoxDecoration(
                        color: c.overlay,
                        shape: BoxShape.circle,
                        border: Border.all(color: c.border),
                      ),
                      child: Icon(Icons.close_rounded, size: 14, color: c.text),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// Where the send dot lives. Empty field: no slot, the field has the whole row. Text in: the
/// dot buds out of the field's right end, stretches away on a thinning neck that snaps, and
/// springs into place while the field gives up the room. Back to empty: pulled back in.
class _SendSlot extends StatefulWidget {
  const _SendSlot({
    required this.shown,
    required this.fieldColor,
    required this.child,
  });
  final bool shown;
  final Color fieldColor;
  final Widget child;

  static const double dot = 46;
  static const double gap = 8;

  @override
  State<_SendSlot> createState() => _SendSlotState();
}

class _SendSlotState extends State<_SendSlot>
    with SingleTickerProviderStateMixin {
  late final AnimationController _c = AnimationController(
    vsync: this,
    duration: Motion.slow * 2,
    reverseDuration: Motion.slow,
    value: widget.shown ? 1 : 0,
  );

  @override
  void didUpdateWidget(_SendSlot old) {
    super.didUpdateWidget(old);
    if (old.shown == widget.shown) return;
    if (Motion.reduced(context)) {
      _c.value = widget.shown ? 1 : 0;
    } else if (widget.shown) {
      _c.forward();
    } else {
      _c.reverse();
    }
  }

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    const size = _SendSlot.dot, gap = _SendSlot.gap;
    return AnimatedBuilder(
      animation: _c,
      child: widget.child,
      builder: (_, child) {
        final t = _c.value;
        if (t == 0) return const SizedBox.shrink();
        // The field gives up the room smoothly while the dot travels out of it.
        final room = Curves.easeOutCubic.transform(t) * (size + gap);
        final travel = Curves.easeOutBack.transform(t);
        // The dot is never small or faded: it is a piece of the field's right end, full
        // size from the start, that pulls away to the right and snaps free.
        final dx = -(size + gap) * (1 - travel);
        // Its colour turns from the field's to the accent once it is out.
        final tint = Curves.easeIn.transform(((t - .2) / .5).clamp(0.0, 1.0));
        // The neck: full height at first (still one piece), pinching to nothing.
        final neck = (1 - t / .55).clamp(0.0, 1.0);
        final neckH = size * Curves.easeIn.transform(neck);
        return SizedBox(
          width: room,
          height: size,
          child: OverflowBox(
            alignment: Alignment.centerRight,
            minWidth: size + gap,
            maxWidth: size + gap,
            child: Stack(
              clipBehavior: Clip.none,
              alignment: Alignment.centerRight,
              children: [
                if (neckH > 0.5)
                  Positioned(
                    // From inside the field's end to the dot's centre.
                    left: -size * .5,
                    right: size / 2 - dx,
                    top: (size - neckH) / 2,
                    height: neckH,
                    child: ClipRRect(
                      borderRadius: BorderRadius.circular(neckH / 2),
                      child: ColoredBox(color: widget.fieldColor),
                    ),
                  ),
                Transform.translate(
                  offset: Offset(dx, 0),
                  child: ColorFiltered(
                    colorFilter: ColorFilter.mode(
                      widget.fieldColor.withValues(alpha: 1 - tint),
                      BlendMode.srcATop,
                    ),
                    child: child,
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}
