/// Every agent of every paired computer. Built from what the app already follows (the pushed status
/// map, the project list, the pending approvals) and, with a hostd that has `agent_sessions`, from
/// `agents_overview` for what only the session files say: the title, the act, the subagents.
library;

import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/agent_approval.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';
import 'package:atlas_mobile/features/agents/agents_provider.dart';
import 'package:atlas_mobile/features/agents/helpers_line.dart';
import 'package:atlas_mobile/features/agents/session_feed.dart';
import 'package:atlas_mobile/features/projects/projects_provider.dart';

/// The last `agents_overview` of a computer: its rows by pane, and the revision they are.
class Overview {
  const Overview(this.agents, this.rev);
  final Map<String, Map<String, dynamic>> agents;
  final String? rev;
}

/// `agents_overview`, read on connect, when a session or a state changes and every [pushedPoll].
/// Null while the computer does not have it.
final agentsOverviewProvider = NotifierProvider.autoDispose
    .family<AgentsOverview, Overview?, MacDevice>(AgentsOverview.new);

class AgentsOverview extends Notifier<Overview?> {
  AgentsOverview(this.device);
  final MacDevice device;

  Timer? _net;
  Timer? _soon;
  bool _inFlight = false;
  Overview? _last;

  @override
  Overview? build() {
    final mux = ref.watch(connectionNotifierProvider(device)).value;
    ref.listen(devicePushEventsProvider(device), (_, next) {
      final ev = next.value?['ev'];
      // At most one read per half second, however many sessions move.
      if (ev == 'agent_session' || ev == 'agent_status') {
        _soon ??= Timer(const Duration(milliseconds: 500), _read);
      }
    });
    ref.onDispose(() {
      _net?.cancel();
      _soon?.cancel();
      _soon = null;
    });
    _net?.cancel();
    if (mux != null) {
      _net = Timer.periodic(pushedPoll, (_) => _read());
      _soon?.cancel();
      _soon = Timer(Duration.zero, _read);
    }
    return _last;
  }

  Future<void> refresh() => _read();

  Future<void> _read() async {
    _soon?.cancel();
    _soon = null;
    final mux = ref.read(connectionNotifierProvider(device)).value;
    if (_inFlight || mux == null || !mux.caps.contains(agentSessionsCap)) {
      return;
    }
    _inFlight = true;
    try {
      final resp = await mux.call('agents_overview', {'rev': _last?.rev ?? ''});
      if (!ref.mounted || resp['ok'] != true) return;
      final data = (resp['data'] as Map).cast<String, dynamic>();
      if (data['unchanged'] == true) return;
      final next = Overview({
        for (final a in (data['agents'] as List?) ?? const [])
          (a as Map)['pane'] as String: a.cast<String, dynamic>(),
      }, data['rev'] as String?);
      _last = next;
      state = next;
      // A session still being read for the first time: its figures are coming.
      if (next.agents.values.any((a) => a['reading'] == true)) {
        _soon ??= Timer(historyPoll, _read);
      }
    } finally {
      _inFlight = false;
    }
  }
}

/// The order of the list.
enum AgentGroup { needsYou, working, idle, done }

class AgentRow {
  const AgentRow({
    required this.device,
    required this.pane,
    required this.status,
    this.title,
    this.project,
    this.worktree,
    this.now,
    this.approval,
    this.question = false,
    this.helpers = const HelperCounts(),
    this.reading = false,
  });

  final MacDevice device;
  final String pane;

  /// The pane's status: the pushed one, else the overview's state.
  final AgentStatus status;
  final String? title;
  final String? project;
  final String? worktree;

  /// What it is doing, in the computer's words.
  final String? now;
  final AgentApproval? approval;
  final bool question;
  final HelperCounts helpers;
  final bool reading;

  bool get needsApproval => approval != null || status.state == 'blocked';

  AgentGroup get group {
    if (needsApproval || question) return AgentGroup.needsYou;
    return switch (status.state) {
      'working' => AgentGroup.working,
      'done' => AgentGroup.done,
      _ => AgentGroup.idle,
    };
  }
}

/// One computer's agents. [away]: not connected, so [rows] are the last ones known, read at [readAt].
class ComputerAgents {
  const ComputerAgents(
    this.device, {
    this.rows = const [],
    this.readAt,
    this.away = false,
    this.loading = false,
  });
  final MacDevice device;
  final List<AgentRow> rows;
  final DateTime? readAt;
  final bool away;
  final bool loading;

  ComputerAgents asAway() =>
      ComputerAgents(device, rows: rows, readAt: readAt, away: true);
}

/// The last rows of each computer, kept while it is away (and while the tab is not watched).
final rosterCacheProvider = Provider<Map<String, ComputerAgents>>((_) => {});

/// The rows of one computer out of what is known about it.
List<AgentRow> agentRows(
  MacDevice device, {
  required Map<String, AgentStatus> statuses,
  required Map<String, AgentApproval> approvals,
  required List<ProjectInfo> projects,
  Overview? overview,
}) {
  final where = <String, (ProjectInfo, AgentStatus)>{
    for (final p in projects)
      for (final (pane, status) in p.agents) pane: (p, status),
  };
  final panes = {...?overview?.agents.keys, ...statuses.keys};
  return [
    for (final pane in panes)
      () {
        final o = overview?.agents[pane];
        final (project, listed) = where[pane] ?? (null, null);
        final status =
            statuses[pane] ??
            listed ??
            AgentStatus(
              state: o?['state'] as String? ?? 'idle',
              agent: o?['agent'] as String? ?? '',
              updatedAt: (o?['since_ms'] as num?)?.toInt() ?? 0,
              stateStartedAt: (o?['since_ms'] as num?)?.toInt() ?? 0,
            );
        return AgentRow(
          device: device,
          pane: pane,
          status: status,
          title: o?['title'] as String? ?? status.title,
          project: o?['project'] as String? ?? project?.name,
          worktree:
              o?['worktree'] as String? ??
              (project?.worktree == true ? project?.branch : null),
          now: o?['now'] as String?,
          approval: approvals[pane],
          question:
              status.state == 'waiting' ||
              status.state == 'working' && o?['needs'] == 'question',
          helpers: HelperCounts.fromJson(
            (o?['subs'] as Map?)?.cast<String, dynamic>(),
          ),
          reading: o?['reading'] == true,
        );
      }(),
  ]..sort(compareRows);
}

/// Who needs the person first (the longest waiting on top), then by group, the newest change first.
int compareRows(AgentRow a, AgentRow b) {
  final group = a.group.index.compareTo(b.group.index);
  if (group != 0) return group;
  final since = a.group == AgentGroup.needsYou
      ? a.status.stateStartedAt.compareTo(b.status.stateStartedAt)
      : b.status.stateStartedAt.compareTo(a.status.stateStartedAt);
  return since != 0 ? since : a.pane.compareTo(b.pane);
}

final computerAgentsProvider = Provider.autoDispose
    .family<ComputerAgents, MacDevice>((ref, device) {
      final connection = ref.watch(connectionNotifierProvider(device));
      final Multiplexer? mux = connection.value;
      final live = mux != null && !mux.isClosed;
      final statuses = ref.watch(agentStatusMapNotifierProvider(device));
      final projects = ref.watch(projectListProvider(device)).value;
      final overview = ref.watch(agentsOverviewProvider(device));
      final cache = ref.read(rosterCacheProvider);
      final last = cache[device.nodeId];
      if (!live || connection.isLoading || !statuses.hasValue) {
        final loading = connection.isLoading || (live && !statuses.hasError);
        if (last != null) return loading ? last : last.asAway();
        return ComputerAgents(device, loading: loading, away: !loading);
      }
      return cache[device.nodeId] = ComputerAgents(
        device,
        rows: agentRows(
          device,
          statuses: statuses.value!,
          approvals: ref
              .read(agentStatusMapNotifierProvider(device).notifier)
              .approvals,
          projects: projects ?? const [],
          overview: overview,
        ),
        readAt: DateTime.now(),
      );
    });
