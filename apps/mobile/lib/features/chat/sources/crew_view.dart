part of 'crew.dart';

/// What the conversation is drawn with.
extension _CrewView on CrewChatSource {
  Widget _below(
    BuildContext context,
    CrewmateEntry crewmate, {
    required bool canSpeak,
    required bool readAloud,
  }) {
    return Stack(
      children: [
        Center(
          child: ModeButton(
            crewmate: crewmate,
            onTap: () =>
                showModeSheet(context, device: device, crewmateId: crewmateId),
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
    );
  }

  Widget _banner(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    return ColoredBox(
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
    );
  }

  Widget _empty(
    BuildContext context,
    WidgetRef ref,
    CrewmateEntry? crewmate,
    CrewState state, {
    required bool canAct,
  }) {
    final l = context.l10n;
    final name = crewmate?.name ?? '';
    return EmptyState(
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
      action: (crewmate?.fromChat ?? false) && canAct && !crewmate!.isArchived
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
    );
  }

  /// What is over the box: an approval of no task of the thread, who else is here, what is queued.
  List<Widget> _footer(
    BuildContext context,
    WidgetRef ref,
    CrewmateEntry? crewmate, {
    required List<CrewmateTask> tasks,
    required bool canAct,
    required bool canApprove,
    required bool inThread,
    required CrewPeople? people,
    required SpeechController speech,
    required bool voiceOn,
  }) {
    final l = context.l10n;
    final pa = crewmate?.pendingApproval;
    final name = crewmate?.name ?? '';
    // Newest first in the server's list: the queue runs oldest first.
    final queued = [
      for (final t in tasks.reversed)
        if (waitsInLine(t, tasks)) t,
    ];
    final updating = ref.watch(crewUpdatingProvider(device));
    return [
      // The approval that matches no task of the thread.
      if (pa != null && !canApprove)
        Padding(
          padding: const EdgeInsets.all(Space.md),
          child: Text(l.mobile_chat_ask_no_approve),
        )
      else if (pa != null && !inThread)
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: Space.md),
          child: CrewmateApprovalBubble(
            look: crewmate?.look,
            approval: pa,
            crewmateName: name,
            onAnswer: (d) => _approve(pa, d),
            loadInput: (pane, req) => loadApprovalInput(ref, device, pane, req),
            voiceAnswer: voiceOn
                ? (words, lang) => _byVoice(pa, words, lang)
                : null,
          ),
        ),
      if (people?.shared ?? false)
        PresenceRow(others: othersOf(_here, people!.me), people: people),
      for (final (i, t) in queued.indexed)
        QueueCard(
          message: QueuedMessage(t.id, t.prompt),
          position: i + 1,
          count: queued.length,
          status: updating
              ? l.mobile_crew_status_waits_update(device.name)
              : t.preparing != null
              ? l.mobile_crew_chat_task_downloading(t.preparing!)
              : t.queuedLabel(l),
          onEdit: canAct ? () => _editQueued(t) : null,
          onRemove: canAct ? () => _cancel(t.id) : null,
        ),
      // A speaker, while a reply is being read.
      SpeakingIndicator(speech: speech),
    ];
  }

  ComposerSpec _composer(
    AppLocalizations l,
    CrewmateEntry? crewmate, {
    required HostInfo? host,
    required CrewmateTask? running,
    required bool online,
    required bool voiceOn,
  }) {
    final held = (host?.canApprove ?? true) ? crewmate?.pendingApproval : null;
    final canAct = host?.canAct ?? true;
    final limits = host?.limits ?? const HostLimits();
    return ComposerSpec(
      enabled: canAct && !(crewmate?.isArchived ?? false),
      note: canAct ? null : l.mobile_chat_view_only,
      photos: true,
      files: true,
      maxPictures: limits.crewFiles,
      maxFiles: limits.crewFiles,
      maxFileBytes: limits.crewFileBytes,
      maxPictureBytes: limits.crewFileBytes,
      // A call waits: a written yes answers it instead of queueing behind it.
      onAnswer: held == null ? null : (text) => _written(l, held, text),
      noFiles: host != null && !host.caps.contains('crew_files')
          ? l.mobile_chat_attach_crewmate_pictures_only(device.name)
          : null,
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
    );
  }

  Widget _threadProblem(AppLocalizations l, WidgetRef ref, Object error) =>
      AsyncView<void>(
        value: AsyncError<void>(error, StackTrace.empty),
        data: (_) => const SizedBox.shrink(),
        errorTitle:
            l.mobile_crew_chat_crewmate_chat_screen_couldn_t_read_thread,
        onRetry: () =>
            ref.invalidate(crewmateTasksProvider((device, crewmateId))),
      );
}
