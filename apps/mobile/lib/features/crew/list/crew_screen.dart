/// The Crew tab: the deck of every crewmate across the paired computers and their crew
/// servers, the "Captain's call" approvals, and the logbook. Also listens for crew-server
/// invites pushed to the phone.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/links.dart';
import 'package:atlas_mobile/core/ui/route_page.dart';
import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/host_refusal_text.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';
import 'package:atlas_mobile/core/ui/async_view.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/attention_card.dart';
import 'package:atlas_mobile/core/ui/computer_state.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/floating_tab_bar.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/protocol_banner.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/crew_updating.dart';
import 'package:atlas_mobile/features/crew/crew_groups.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/features/crew/first_mate_sheet.dart';
import 'package:atlas_mobile/features/crew/invite_sheet.dart';
import 'package:atlas_mobile/features/crew/list/crew_skeleton.dart';
import 'package:atlas_mobile/features/crew/list/crew_deck.dart';
import 'package:atlas_mobile/features/crew/list/crew_group_header.dart';
import 'package:atlas_mobile/features/crew/list/crewmate_row.dart';
import 'package:atlas_mobile/features/crew/digest/digests_screen.dart';
import 'package:atlas_mobile/features/crew/list/needs_you_card.dart';
import 'package:atlas_mobile/features/crew/run/crew_run_strip.dart';
import 'package:atlas_mobile/features/crew/list/pause_card.dart';
import 'package:atlas_mobile/features/crew/new_crewmate_sheet.dart';
import 'package:atlas_mobile/features/crew/ops/crew_audit_screen.dart';
import 'package:atlas_mobile/features/crew/ops/crew_knowledge_screen.dart';
import 'package:atlas_mobile/features/crew/ops/crew_settings_screen.dart';
import 'package:atlas_mobile/features/crew/people/crew_people_screen.dart';
import 'package:atlas_mobile/features/crew/permissions/mode_text.dart';
import 'package:atlas_mobile/core/ui/problem.dart';

/// A crew server with crewmates: what its pause control needs.
typedef _Pausable = ({MacDevice device, String name, bool paused});

class CrewScreen extends ConsumerStatefulWidget {
  const CrewScreen({super.key});
  @override
  ConsumerState<CrewScreen> createState() => _CrewScreenState();
}

class _CrewScreenState extends ConsumerState<CrewScreen> {
  final Map<String, MacDevice> _inviteDeviceMap = {};
  final Set<String> _shownInvites = {};

  void _onNewInvites(List<ComputerInvite> invites) {
    for (final invite in invites) {
      if (_shownInvites.contains(invite.url)) continue;
      final device = _inviteDeviceMap[invite.url];
      if (device == null) continue;
      _shownInvites.add(invite.url);
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        showModalBottomSheet<void>(
          context: context,
          isScrollControlled: true,
          builder: (_) => InviteSheet(
            invite: invite,
            fromDevice: device,
            onDismiss: () {
              _shownInvites.remove(invite.url);
              ref.read(computerInvitesProvider.notifier).remove(invite.url);
            },
          ),
        ).then((_) => _shownInvites.remove(invite.url));
      });
    }
  }

  /// One crew server's controls for a title line: "Pause all" while it runs (a paused one has its banner with
  /// Resume below), then its options.
  List<Widget> _serverControls(_Pausable p, bool showServer) => [
    if (!p.paused)
      PauseAllButton(
        serverName: p.name,
        onSet: (v) => setCrewPaused(ref, p.device, v),
      ),
    IconButton(
      tooltip: context.l10n.mobile_crew_first_mate_new_task,
      icon: const Icon(Icons.edit_square),
      onPressed: () => showFirstMateSheet(context, p.device),
    ),
    _CrewOpsMenu(device: p.device, serverName: p.name, showServer: showServer),
  ];

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final devicesAsync = ref.watch(crewDevicesProvider);
    // `.value` is null until the computers are listed (a spinner below) or when listing failed (an error below):
    // never an empty list that reads as "no computers, no crew".
    final devices = devicesAsync.value ?? const <MacDevice>[];

    // Listen for computer_invite pushes.
    for (final device in devices) {
      ref.listen(devicePushEventsProvider(device), (_, next) {
        next.whenData((event) {
          if (event['ev'] != 'computer_invite') return;
          final invite = ComputerInvite(
            url: event['url'] as String? ?? '',
            name: event['name'] as String? ?? '',
          );
          if (invite.url.isEmpty) return;
          _inviteDeviceMap[invite.url] = device;
          ref.read(computerInvitesProvider.notifier).add(invite);
        });
      });
    }
    // Invites already waiting when the phone connected: no push announces them any more.
    ref.listen(pendingInvitesProvider, (_, next) {
      next.whenData((pending) {
        for (final p in pending) {
          _inviteDeviceMap[p.invite.url] = p.device;
          ref.read(computerInvitesProvider.notifier).add(p.invite);
        }
      });
    });
    ref.listen<List<ComputerInvite>>(computerInvitesProvider, (_, invites) {
      _onNewInvites(invites);
    });

    // Collect and sort all crewmates across devices.
    final allEntries = <CrewEntry>[];
    final crewServerDevices = <MacDevice>[];
    // Each crew server with something to pause, and whether it is paused.
    final pausable = <_Pausable>[];

    // Nothing to list yet: the computers, or any computer's crew, are still loading. Not "No crew yet".
    var loading = devicesAsync.isLoading && !devicesAsync.hasValue;
    // Computers whose crew could not be read and that have nothing to show from before: why, per computer.
    final failed = <({MacDevice device, Object error})>[];
    // Computers still on their first answer: neither their crew nor an error to show yet.
    final reaching = <MacDevice>[];
    // Computers that announced an update: they say that, whatever else is wrong with them meanwhile.
    final updating = <MacDevice>[];
    // The crew groups (#804) of each crew server, for the logbook.
    final serverGroups =
        <({MacDevice device, String hostName, List<CrewGroup> groups})>[];
    for (final device in devices) {
      final crew = ref.watch(crewProvider(device));
      final isUpdating = ref.watch(crewUpdatingProvider(device));
      if (isUpdating) updating.add(device);
      if (crew.isLoading && !crew.hasValue && !isUpdating) {
        loading = true;
        reaching.add(device);
      }
      if (crew.hasError && !crew.hasValue && !isUpdating) {
        failed.add((device: device, error: crew.error!));
      }
      // `value` of an `AsyncValue` that is reloading or in error keeps the last answer: the crew stays on
      // screen while the link comes back.
      final data = crew.value;
      final online =
          ref.watch(connectionNotifierProvider(device)).value != null;
      if (data != null) {
        if (data.isCrewServer) crewServerDevices.add(device);
        if (data.isCrewServer && data.crewmates.isNotEmpty) {
          pausable.add((
            device: device,
            name: data.hostName,
            paused: data.paused,
          ));
        }
        for (final crewmate in data.crewmates) {
          allEntries.add((
            crewmate: crewmate,
            device: device,
            hostName: data.hostName,
            online: online,
          ));
        }
        if (data.isCrewServer) {
          serverGroups.add((
            device: device,
            hostName: data.hostName,
            groups: ref.watch(crewGroupsProvider(device)).value ?? const [],
          ));
        }
      }
    }

    final multipleServers =
        allEntries.map((e) => e.device.nodeId).toSet().length > 1;

    // Sort: needs_you first, then by last.ts desc.
    allEntries.sort((a, b) {
      final ra = a.crewmate.state == 'needs_you'
          ? 0
          : a.crewmate.state == 'working'
          ? 1
          : 2;
      final rb = b.crewmate.state == 'needs_you'
          ? 0
          : b.crewmate.state == 'working'
          ? 1
          : 2;
      if (ra != rb) return ra.compareTo(rb);
      final ta = a.crewmate.last?.ts ?? 0;
      final tb = b.crewmate.last?.ts ?? 0;
      return tb.compareTo(ta);
    });

    final needsYou = allEntries.where(needsCaptain).toList();
    final mismatch = [
      for (final d in devices) ?ref.watch(protocolMismatchProvider(d)),
    ].firstOrNull;

    return Scaffold(
      body: Stack(
        children: [
          SafeArea(
            bottom: false,
            child: allEntries.isEmpty && loading && failed.isEmpty
                ? const CrewSkeleton()
                : allEntries.isEmpty && devicesAsync.hasError
                ? _CrewError(
                    title: context
                        .l10n
                        .mobile_crew_list_crew_screen_couldn_t_list_computers,
                    error: devicesAsync.error!,
                    onRetry: () => ref.invalidate(crewDevicesProvider),
                  )
                : allEntries.isEmpty && devices.length == 1 && failed.isNotEmpty
                ? _CrewError(
                    title: context
                        .l10n
                        .mobile_crew_list_crew_screen_couldn_t_read_crew,
                    error: failed.single.error,
                    onRetry: () => ref.invalidate(crewProvider(devices.single)),
                  )
                : allEntries.isEmpty &&
                      (failed.isNotEmpty || updating.isNotEmpty)
                // Several computers, none loaded: each one's own state (its error and its own "Try again", or
                // still reaching), never only the first computer's error and one "Try again" for all.
                ? ListView(
                    padding: const EdgeInsets.only(
                      top: Space.lg,
                      bottom: Space.xl + kFloatingBarScrollPad,
                    ),
                    children: [
                      ProtocolBanner(devices: devices),
                      for (final d in updating)
                        _ComputerReaching(device: d, updating: true),
                      for (final d in reaching) _ComputerReaching(device: d),
                      for (final f in failed)
                        _ComputerFailed(
                          device: f.device,
                          error: f.error,
                          onRetry: () => ref.invalidate(crewProvider(f.device)),
                        ),
                    ],
                  )
                : allEntries.isEmpty
                ? Padding(
                    padding: const EdgeInsets.only(
                      bottom: kFloatingBarScrollPad,
                    ),
                    // Three different empties, each with its next step: a computer too old to list its crew
                    // (say why), no crew server anywhere (what the crew is and how to get one), a crew server
                    // with nobody on it yet (recruit).
                    child: mismatch != null
                        ? EmptyState(
                            icon: ShipFlagIcon(
                              color: c.faint,
                              accentColor: c.accent,
                              size: 64,
                            ),
                            title: mismatch.title,
                            message: mismatch.message,
                          )
                        : crewServerDevices.isEmpty
                        ? EmptyState(
                            icon: ShipFlagIcon(
                              color: c.faint,
                              accentColor: c.accent,
                              size: 64,
                            ),
                            title: context
                                .l10n
                                .mobile_crew_list_crew_screen_set_up_crew,
                            message: context
                                .l10n
                                .mobile_crew_list_crew_screen_atlas_crew_runs_agents,
                            action: FilledButton.icon(
                              onPressed: () => context.push('/pair'),
                              icon: const Icon(
                                Icons.qr_code_scanner_rounded,
                                size: 18,
                              ),
                              label: Text(
                                context
                                    .l10n
                                    .mobile_crew_list_crew_screen_pair_crew_server,
                              ),
                            ),
                            guide: (
                              context
                                  .l10n
                                  .mobile_crew_list_crew_screen_how_install_crew_server,
                              AtlasLinks.crewSetup,
                            ),
                          )
                        : EmptyState(
                            icon: ShipFlagIcon(
                              color: c.faint,
                              accentColor: c.accent,
                              size: 64,
                            ),
                            title: context
                                .l10n
                                .mobile_crew_list_crew_screen_crew_empty,
                            message: context
                                .l10n
                                .mobile_crew_list_crew_screen_recruit_first_crewmate_name,
                            action: FilledButton.icon(
                              onPressed: () => showNewCrewmateSheet(
                                context,
                                crewServerDevices,
                              ),
                              icon: const Icon(Icons.add_rounded, size: 18),
                              label: Text(
                                context.l10n.mobile_crew_list_crew_deck_recruit,
                              ),
                            ),
                            guide: (
                              context
                                  .l10n
                                  .mobile_crew_list_crew_screen_about_crewmates,
                              AtlasLinks.docs('crew', 'crewmates'),
                            ),
                          ),
                  )
                : CustomScrollView(
                    slivers: [
                      // One crew server: its controls sit on the title line. Several: a line per server,
                      // named, under the title.
                      SliverToBoxAdapter(
                        child: TabTitle(
                          // i18n-ignore: product or engine name
                          'Crew',
                          actions: pausable.length == 1
                              ? _serverControls(pausable.single, false)
                              : const [],
                        ),
                      ),
                      SliverToBoxAdapter(
                        child: ProtocolBanner(devices: devices),
                      ),
                      for (final d in updating)
                        SliverToBoxAdapter(
                          child: _ComputerReaching(device: d, updating: true),
                        ),
                      for (final p in pausable) ...[
                        if (pausable.length > 1)
                          SliverToBoxAdapter(
                            child: Padding(
                              padding: const EdgeInsets.only(left: Space.lg),
                              child: Row(
                                children: [
                                  Expanded(
                                    child: Text(
                                      p.name,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: Theme.of(context)
                                          .textTheme
                                          .titleSmall!
                                          .copyWith(color: c.muted),
                                    ),
                                  ),
                                  ..._serverControls(p, true),
                                ],
                              ),
                            ),
                          ),
                        if (p.paused)
                          SliverToBoxAdapter(
                            child: PausedBanner(
                              serverName: p.name,
                              showServer: pausable.length > 1,
                              onSet: (v) => setCrewPaused(ref, p.device, v),
                            ),
                          ),
                      ],
                      // A computer that has not answered (or failed) says so on its own, above the crew of
                      // the computers that did; its "Try again" asks only that computer.
                      for (final d in reaching)
                        SliverToBoxAdapter(child: _ComputerReaching(device: d)),
                      for (final f in failed)
                        SliverToBoxAdapter(
                          child: _ComputerFailed(
                            device: f.device,
                            error: f.error,
                            onRetry: () =>
                                ref.invalidate(crewProvider(f.device)),
                          ),
                        ),
                      SliverToBoxAdapter(
                        child: CrewRunStrip(
                          entries: allEntries,
                          onOpen: (e) => _openCrewmate(context, e),
                        ),
                      ),
                      SliverToBoxAdapter(
                        child: CrewDeck(
                          entries: allEntries,
                          onOpen: (e) => _openCrewmate(context, e),
                          onRecruit: crewServerDevices.isEmpty
                              ? null
                              : () => showNewCrewmateSheet(
                                  context,
                                  crewServerDevices,
                                ),
                        ),
                      ),
                      if (needsYou.isNotEmpty) ...[
                        SliverToBoxAdapter(
                          child: Padding(
                            padding: EdgeInsets.fromLTRB(
                              Space.lg,
                              Space.md,
                              Space.lg,
                              0,
                            ),
                            child: SectionHeader(
                              context
                                  .l10n
                                  .mobile_crew_list_crew_screen_captain_s_call,
                            ),
                          ),
                        ),
                        SliverList.list(
                          children: [
                            for (final e in needsYou)
                              NeedsYouCard(
                                entry: e,
                                loadInput: (pane, req) =>
                                    loadApprovalInput(ref, e.device, pane, req),
                                voiceAnswer:
                                    e.crewmate.pendingApproval == null ||
                                        !(ref
                                                .watch(
                                                  crewVoiceProvider(e.device),
                                                )
                                                .value
                                                ?.enabled ??
                                            false)
                                    ? null
                                    : (transcript, lang) =>
                                          answerApprovalByVoice(
                                            ref,
                                            e.device,
                                            e.crewmate.pendingApproval!,
                                            transcript,
                                            lang,
                                          ),
                                onAnswer: (d) =>
                                    answerApproval(
                                      ref,
                                      e.device,
                                      e.crewmate.pendingApproval!,
                                      d.allow,
                                      scope: d.scope,
                                      comment: d.comment,
                                    ).catchError((Object err) {
                                      if (context.mounted) {
                                        ScaffoldMessenger.of(context)
                                            .showSnackBar(
                                              SnackBar(
                                                content: Text(
                                                  approvalFailureText(
                                                    context.l10n,
                                                    err,
                                                  ),
                                                ),
                                              ),
                                            );
                                      }
                                    }),
                                onAnswerTask: (value) =>
                                    answerWaitingAction(
                                      ref,
                                      e.device,
                                      e.crewmate.id,
                                      e.crewmate.waitingTask!,
                                      value,
                                    ).catchError((Object err) {
                                      if (context.mounted) {
                                        ScaffoldMessenger.of(
                                          context,
                                        ).showSnackBar(
                                          SnackBar(
                                            content: Text(
                                              problemLine(context.l10n, err),
                                            ),
                                          ),
                                        );
                                      }
                                    }),
                                onTap: () => _openCrewmate(context, e),
                              ),
                          ],
                        ),
                      ],
                      ..._logbook(
                        context,
                        allEntries,
                        multipleServers,
                        serverGroups,
                      ),
                      const SliverToBoxAdapter(
                        child: SizedBox(
                          height: Space.xl + kFloatingBarScrollPad,
                        ),
                      ),
                    ],
                  ),
          ),
        ],
      ),
    );
  }

  /// The logbook: one list as ever, or, when a crew server has groups (#804), a list per group naming its server
  /// and then the crewmates of the default group under the usual heading.
  List<Widget> _logbook(
    BuildContext context,
    List<CrewEntry> allEntries,
    bool multipleServers,
    List<({MacDevice device, String hostName, List<CrewGroup> groups})>
    serverGroups,
  ) {
    final c = AtlasColors.of(context);
    final split = groupCrewEntries(allEntries, serverGroups);
    const headerPadding = EdgeInsets.fromLTRB(Space.lg, Space.md, Space.lg, 0);
    Widget rows(List<CrewEntry> entries, bool showServer) => SliverList.list(
      children: [
        for (var i = 0; i < entries.length; i++)
          EnterFade(
            index: i,
            child: CrewmateRow(
              entry: entries[i],
              showServer: showServer,
              last: i == entries.length - 1,
              planPct: entries[i].online
                  ? planHigh(
                      ref.watch(planUsageProvider(entries[i].device)).value ??
                          const [],
                      entries[i].crewmate.id,
                    )
                  : null,
              onTap: () => _openCrewmate(context, entries[i]),
            ),
          ),
      ],
    );
    return [
      for (final g in split.groups) ...[
        SliverToBoxAdapter(
          child: Padding(
            padding: headerPadding,
            child: CrewGroupHeader(
              device: g.device,
              hostName: g.hostName,
              group: g.group,
            ),
          ),
        ),
        if (g.entries.isEmpty)
          SliverToBoxAdapter(
            child: Padding(
              padding: const EdgeInsets.fromLTRB(Space.lg, 0, Space.lg, 0),
              child: Text(
                context
                    .l10n
                    .mobile_crew_list_crew_screen_no_crewmates_group_yet,
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(color: c.muted),
              ),
            ),
          )
        else
          rows(g.entries, false),
      ],
      if (split.groups.isEmpty || split.rest.isNotEmpty) ...[
        SliverToBoxAdapter(
          child: Padding(
            padding: headerPadding,
            child: SectionHeader(
              context.l10n.mobile_crew_list_crew_screen_logbook,
            ),
          ),
        ),
        rows(split.rest, multipleServers),
      ],
    ];
  }

  void _openCrewmate(BuildContext context, CrewEntry e) {
    context.push(
      '/crew/${e.device.nodeId}/${e.crewmate.id}',
      extra: {'device': e.device},
    );
  }
}

/// A computer whose crew is still being asked for, or that is being updated: its name and a spinner, beside the
/// crew of the others.
class _ComputerReaching extends StatelessWidget {
  const _ComputerReaching({required this.device, this.updating = false});
  final MacDevice device;
  final bool updating;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(Space.lg, 0, Space.lg, Space.md),
      child: Row(
        children: [
          const SizedBox.square(
            dimension: 16,
            child: CircularProgressIndicator(strokeWidth: 2),
          ),
          const SizedBox(width: Space.sm),
          // Wraps: at the largest text "Reaching <computer>…" is wider than the phone.
          Expanded(
            child: Text(
              updating
                  ? context.l10n.mobile_crew_status_updating(device.name)
                  : context.l10n.mobile_ui_computer_state_reaching(device.name),
              style: Theme.of(context).textTheme.bodyMedium!
                  .copyWith(color: c.muted),
            ),
          ),
        ],
      ),
    );
  }
}

/// One computer whose crew could not be read, with its own "Try again". A computer that is off says so with the
/// shared sentence ([DeviceOffline]) and retries its connection; one on another protocol shows its update
/// message and no retry (it would fail the same way); anything else shows the server's own error, named.
class _ComputerFailed extends ConsumerWidget {
  const _ComputerFailed({
    required this.device,
    required this.error,
    required this.onRetry,
  });
  final MacDevice device;
  final Object error;
  final VoidCallback onRetry;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final (title, body, retry) = switch (error) {
      DeviceOffline() => (
        context.l10n.mobile_crew_list_crew_screen_can_t_reach(device.name),
        unreachableMessage(context.l10n),
        () => ref.invalidate(connectionNotifierProvider(device)),
      ),
      DeviceProtocolMismatch(:final mismatch) => (
        mismatch.title,
        mismatch.message,
        null,
      ),
      final HostRefusal refusal => (
        context.l10n.mobile_crew_list_crew_screen_couldn_t_read_s(device.name),
        hostRefusalText(context.l10n, refusal, where: device.name),
        onRetry,
      ),
      _ => (
        context.l10n.mobile_crew_list_crew_screen_couldn_t_read_s(device.name),
        errorText(error),
        onRetry,
      ),
    };
    return AttentionCard(
      margin: const EdgeInsets.fromLTRB(Space.lg, 0, Space.lg, Space.md),
      icon: Icons.error_outline_rounded,
      title: title,
      body: body,
      actions: [
        if (retry != null)
          OutlinedButton(
            onPressed: retry,
            child: Text(context.l10n.mobile_crew_run_retry),
          ),
      ],
    );
  }
}

/// The Crew tab when no crew could be read: the shared offline / update / error state with "Try again"
/// (`AsyncView`'s words), under the tab's floating bar.
class _CrewError extends StatelessWidget {
  const _CrewError({
    required this.title,
    required this.error,
    required this.onRetry,
  });
  final String title;
  final Object error;
  final VoidCallback onRetry;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: kFloatingBarScrollPad),
    child: AsyncView<void>(
      value: AsyncError<void>(error, StackTrace.empty),
      data: (_) => const SizedBox.shrink(),
      errorTitle: title,
      onRetry: onRetry,
    ),
  );
}

/// Crew settings and the crew-wide audit of one crew server: an options button for a title line.
class _CrewOpsMenu extends StatelessWidget {
  const _CrewOpsMenu({
    required this.device,
    required this.serverName,
    required this.showServer,
  });
  final MacDevice device;
  final String serverName;
  final bool showServer;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return PopupMenuButton<String>(
      key: const Key('crew-ops-menu'),
      tooltip: showServer
          ? context.l10n.mobile_crew_list_crew_screen_crew_options(serverName)
          : context.l10n.mobile_crew_list_crew_screen_crew_options_2,
      icon: Icon(Icons.tune_rounded, size: 20, color: c.muted),
      onSelected: (v) => switch (v) {
        // Groups, teams and who reports to whom (#698).
        'org' => context.push('/crew/org'),
        _ => pushScreen<void>(context, switch (v) {
          'settings' => CrewSettingsScreen(device: device),
          'people' => CrewPeopleScreen(device: device, serverName: serverName),
          'memory' => CrewKnowledgeScreen(device: device),
          'digests' => DigestsScreen(device: device),
          _ => CrewAuditScreen(device: device, title: serverName),
        }),
      },
      itemBuilder: (_) => [
        PopupMenuItem(
          value: 'settings',
          child: Text(context.l10n.mobile_crew_list_crew_screen_crew_settings),
        ),
        PopupMenuItem(
          value: 'people',
          child: Text(context.l10n.mobile_crew_people_title),
        ),
        PopupMenuItem(
          value: 'memory',
          child: Text(context.l10n.mobile_crew_knowledge_title),
        ),
        PopupMenuItem(
          value: 'audit',
          child: Text(context.l10n.mobile_crew_list_crew_screen_crew_audit),
        ),
        PopupMenuItem(
          value: 'org',
          child: Text(context.l10n.mobile_crew_org_title),
        ),
        PopupMenuItem(
          value: 'digests',
          child: Text(context.l10n.mobile_crew_digest_menu),
        ),
      ],
    );
  }
}
