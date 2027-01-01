/// Every agent of every paired computer. Built from what the app already follows (the pushed status
/// map, the project list, the pending approvals) and, with a hostd that has `agent_sessions`, from
/// `agents_overview` for what only the session files say: the title, the act, the subagents.
library;

import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/features/agents/roster/roster_cache.dart';
import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/agent_approval.dart';
import 'package:atlas_mobile/core/protocol/chat_wire.dart'
    show ChatAsk, oneAgentCap;
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';
import 'package:atlas_mobile/features/agents/agents_provider.dart';
import 'package:atlas_mobile/features/agents/helpers_line.dart';
import 'package:atlas_mobile/features/agents/session_feed.dart';
import 'package:atlas_mobile/features/projects/projects_provider.dart';

/// The last `agents_overview` of a computer: its rows by pane, and the revision they are.
class Overview {
  const Overview(this.agents, this.rev, {this.failed = false});

  /// The last read did not answer: [agents] are the ones from before.
  final bool failed;

  /// By row id: a terminal's pane, or `chat:<conversation>`.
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

  /// The least time between two reads asked for by pushes: one to a quiet list is read at once, a burst of
  /// them at most this often.
  static const _gap = Duration(milliseconds: 150);
  DateTime _readAt = DateTime.fromMillisecondsSinceEpoch(0);
  bool _inFlight = false;

  /// A change was pushed while a read was under way: that read may not have it.
  bool _again = false;
  Overview? _last;

  @override
  Overview? build() {
    final mux = ref.watch(connectionNotifierProvider(device)).value;
    ref.listen(devicePushEventsProvider(device), (_, next) {
      final ev = next.value?['ev'];
      if (ev == 'agent_session' || ev == 'agent_status') _readSoon();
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

  void _readSoon() {
    final wait = _gap - DateTime.now().difference(_readAt);
    _soon ??= Timer(wait.isNegative ? Duration.zero : wait, _read);
  }

  Future<void> _read() async {
    _soon?.cancel();
    _soon = null;
    final mux = ref.read(connectionNotifierProvider(device)).value;
    if (mux == null) return;
    if (_inFlight) {
      _again = true;
      return;
    }
    final chats = mux.caps.contains(oneAgentCap);
    if (!chats && !mux.caps.contains(agentSessionsCap)) return;
    _inFlight = true;
    _readAt = DateTime.now();
    try {
      final resp = await mux.call('agents_overview', {
        'rev': _last?.rev ?? '',
        if (chats) 'chats': true,
      });
      if (!ref.mounted) return;
      if (resp['ok'] != true) {
        state = Overview(_last?.agents ?? const {}, _last?.rev, failed: true);
        _soon ??= Timer(const Duration(seconds: 2), _read);
        return;
      }
      final data = (resp['data'] as Map).cast<String, dynamic>();
      if (data['unchanged'] == true) {
        if (state?.failed ?? false) state = _last;
        return;
      }
      final next = Overview({
        for (final a in (data['agents'] as List?) ?? const [])
          ((a as Map)['id'] ?? a['pane']) as String: a.cast<String, dynamic>(),
      }, data['rev'] as String?);
      _last = next;
      state = next;
      // A session still being read for the first time: its figures are coming.
      if (next.agents.values.any((a) => a['reading'] == true)) {
        _soon ??= Timer(historyPoll, _read);
      }
    } finally {
      _inFlight = false;
      if (_again && ref.mounted) {
        _again = false;
        _readSoon();
      }
    }
  }
}

/// What a row of the list is.
enum AgentKind { terminal, chat, crew }

/// The order of the list.
enum AgentGroup { needsYou, working, idle, done, ended }

class AgentRow {
  const AgentRow({
    required this.device,
    required this.pane,
    required this.status,
    this.kind = AgentKind.terminal,
    this.title,
    this.name,
    this.parent,
    this.look,
    this.queued = 0,
    this.project,
    this.worktree,
    this.now,
    this.said,
    this.ask,
    this.approval,
    this.question = false,
    this.helpers = const HelperCounts(),
    this.reading = false,
  });

  final MacDevice device;

  /// The row's id: a terminal's pane, `chat:<conversation>`, or `crew:<crewmate>`.
  final String pane;
  final AgentKind kind;

  /// What the computer calls it (a profile's or a crewmate's name, else the directory's).
  final String? name;

  /// The row it is a helper of.
  final String? parent;
  final Map<String, dynamic>? look;
  final int queued;

  /// The conversation of a chat row, and of a terminal row whose session is a chat too.
  String? get conversation =>
      kind == AgentKind.chat ? pane.substring('chat:'.length) : null;

  /// The crewmate of a crew row.
  String? get crewmate =>
      kind == AgentKind.crew ? pane.substring('crew:'.length) : null;

  /// The pane's status: the pushed one, else the overview's state.
  final AgentStatus status;
  final String? title;
  final String? project;
  final String? worktree;

  /// What it is doing, in the computer's words.
  final String? now;

  /// The last thing it said.
  final String? said;

  /// What it waits for the person to answer, where the row already knows it.
  final String? ask;
  final AgentApproval? approval;
  final bool question;
  final HelperCounts helpers;
  final bool reading;

  /// What is drawn of it, as the phone keeps it. A held call is not kept: by the next launch it may be answered.
  Map<String, Object?> toJson() => {
    'pane': pane,
    'kind': kind.name,
    'title': title,
    'name': name,
    'parent': parent,
    'look': look,
    'queued': queued,
    'project': project,
    'worktree': worktree,
    'now': now,
    'said': said,
    'question': question,
    'state': status.state,
    'agent': status.agent,
    'since': status.stateStartedAt,
    'ended': status.ended,
    'helpers': [helpers.running, helpers.waiting, helpers.done, helpers.failed],
  };

  factory AgentRow.fromJson(MacDevice device, Map<String, dynamic> j) {
    final helpers = (j['helpers'] as List).cast<int>();
    return AgentRow(
      device: device,
      pane: j['pane'] as String,
      kind: AgentKind.values.byName(j['kind'] as String),
      title: j['title'] as String?,
      name: j['name'] as String?,
      parent: j['parent'] as String?,
      look: (j['look'] as Map?)?.cast(),
      queued: j['queued'] as int,
      project: j['project'] as String?,
      worktree: j['worktree'] as String?,
      now: j['now'] as String?,
      said: j['said'] as String?,
      question: j['question'] as bool,
      status: AgentStatus(
        state: j['state'] as String,
        agent: j['agent'] as String,
        updatedAt: j['since'] as int,
        stateStartedAt: j['since'] as int,
        ended: j['ended'] == true,
      ),
      helpers: HelperCounts(
        running: helpers[0],
        waiting: helpers[1],
        done: helpers[2],
        failed: helpers[3],
      ),
    );
  }

  bool get needsApproval => approval != null || status.state == 'blocked';

  AgentGroup get group {
    // Whatever it was doing, it left: nothing of it is waited for.
    if (status.ended) return AgentGroup.ended;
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
    this.failed = false,
  });
  final MacDevice device;

  /// Connected, but a read did not answer: [rows] may be old or not all of them.
  final bool failed;
  final List<AgentRow> rows;
  final DateTime? readAt;
  final bool away;
  final bool loading;

  ComputerAgents asAway() =>
      ComputerAgents(device, rows: rows, readAt: readAt, away: true);
}

/// A held call in a line: the tool and what it would run or touch.
String callLine(String? tool, Object? input) {
  final map = input is Map ? input : null;
  final what = map?['command'] ?? map?['file_path'] ?? map?['path'];
  return [?tool, if (what != null) '$what'].join(': ');
}

/// The question or the call a chat waits on, in a line. The overview only says that it waits; [since] reads it
/// again when the row changes.
final waitingChatProvider = FutureProvider.autoDispose
    .family<String?, (MacDevice, String, int)>((ref, key) async {
      final (device, conversation, _) = key;
      final mux = await requireMux(ref, device);
      // `peek`: reading it must not take back a chat a terminal holds.
      final reply = await mux.call('chat_open', {
        'conversation': conversation,
        'peek': true,
      });
      if (reply['ok'] != true) return null;
      final asks = (reply['data'] as Map)['asks'] as List? ?? const [];
      if (asks.isEmpty) return null;
      final ask = ChatAsk.fromJson((asks.first as Map).cast());
      if (ask.question) return ask.questions.firstOrNull?.question;
      final line = callLine(ask.tool, ask.input);
      return ask.input == null ? ask.title ?? line : line;
    });

/// A crewmate as a row of the same list.
AgentRow crewRow(MacDevice device, CrewmateEntry m) {
  final since = (m.last?.ts ?? 0) * 1000;
  final pending = m.pendingApproval;
  return AgentRow(
    device: device,
    pane: 'crew:${m.id}',
    kind: AgentKind.crew,
    name: m.name,
    title: m.name,
    look: m.look,
    queued: m.queued,
    now: m.last?.text,
    ask: pending != null
        ? callLine(pending.toolName, pending.toolInput)
        : m.waitingTask?.action.question,
    question: pending == null && m.state == 'needs_you',
    status: AgentStatus(
      state: pending != null
          ? 'blocked'
          : switch (m.state) {
              // i18n-ignore: a protocol state
              'working' => 'working',
              // i18n-ignore: a protocol state
              'needs_you' => 'waiting',
              // i18n-ignore: a protocol state
              _ => 'idle',
            },
      agent: m.agent,
      updatedAt: since,
      stateStartedAt: since,
    ),
  );
}

/// The list as it is drawn: who has no parent in it, each with its helpers, both in [compareRows] order. A family
/// stands where its most urgent member would.
List<(AgentRow, List<AgentRow>)> familiesOf(List<AgentRow> rows) {
  final ids = {for (final r in rows) (r.device.nodeId, r.pane)};
  final children = <(String, String), List<AgentRow>>{};
  final roots = <AgentRow>[];
  for (final r in rows) {
    final parent = r.parent;
    if (parent != null && ids.contains((r.device.nodeId, parent))) {
      children.putIfAbsent((r.device.nodeId, parent), () => []).add(r);
    } else {
      roots.add(r);
    }
  }
  // Helpers of helpers are shown under the one at the top.
  List<AgentRow> under(AgentRow r) => [
    for (final c
        in children[(r.device.nodeId, r.pane)] ?? const <AgentRow>[]) ...[
      c,
      ...under(c),
    ],
  ];
  final out = [for (final r in roots) (r, under(r)..sort(compareRows))];
  AgentRow first((AgentRow, List<AgentRow>) f) =>
      f.$2.isNotEmpty && f.$2.first.group.index < f.$1.group.index
      ? f.$2.first
      : f.$1;
  return out..sort((a, b) => compareRows(first(a), first(b)));
}

/// The rows of one computer out of what is known about it.
List<AgentRow> agentRows(
  MacDevice device, {
  required Map<String, AgentStatus> statuses,
  required Map<String, AgentApproval> approvals,
  required List<ProjectInfo> projects,
  Overview? overview,
  List<CrewmateEntry> crewmates = const [],
}) {
  final where = <String, (ProjectInfo, AgentStatus)>{
    for (final p in projects)
      for (final (pane, status) in p.agents) pane: (p, status),
  };
  final panes = {...?overview?.agents.keys, ...statuses.keys};
  return [
    for (final m in crewmates)
      if (!m.isArchived) crewRow(device, m),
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
          kind: o?['kind'] == 'chat' ? AgentKind.chat : AgentKind.terminal,
          title: o?['title'] as String? ?? status.title,
          name: (o?['profile'] as Map?)?['name'] as String?,
          parent: o?['parent'] as String?,
          look: (o?['look'] as Map?)?.cast<String, dynamic>(),
          queued: (o?['queued'] as num?)?.toInt() ?? 0,
          project: o?['project'] as String? ?? project?.name,
          worktree:
              o?['worktree'] as String? ??
              (project?.worktree == true ? project?.branch : null),
          now: o?['now'] as String?,
          said: o?['last'] as String? ?? status.lastMessage,
          approval: approvals[pane],
          question:
              o?['needs'] == 'question' ||
              status.state == 'waiting' && o?['needs'] != 'approval' ||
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
      // Read again once what was kept has been read.
      ref.watch(rosterLoadedProvider);
      final cache = ref.read(rosterCacheProvider);
      final last = cache.of(device);
      // Held but silent for two seconds: what is known of it is from before.
      final stalled = ref.watch(linkStalledProvider(device));
      if (stalled && last != null) return last.asAway();
      if (!live || connection.isLoading) {
        final loading = connection.isLoading;
        if (last != null) return loading ? last : last.asAway();
        return ComputerAgents(device, loading: loading, away: !loading);
      }
      // Each source adds its rows by itself: one that fails or is slow hides nothing of the others.
      final failed = statuses.hasError || (overview?.failed ?? false);
      // The chats are only in the overview: until it answers, an empty terminal list says nothing.
      final awaited =
          mux.caps.contains(oneAgentCap) &&
          overview?.rev == null &&
          !(overview?.failed ?? false);
      if (awaited && last != null) return last;
      final unread = awaited || !statuses.hasValue && (overview?.rev == null);
      final rows = agentRows(
        device,
        statuses: statuses.value ?? const {},
        approvals: ref
            .read(agentStatusMapNotifierProvider(device).notifier)
            .approvals,
        projects: projects ?? const [],
        overview: overview,
        // A computer with no crew, or one this phone may not read, adds no rows.
        crewmates: ref.watch(crewProvider(device)).value?.crewmates ?? const [],
      );
      final mine = ComputerAgents(
        device,
        // Nothing of the computer's own read yet: what was known before stays.
        rows: unread && rows.isEmpty ? last?.rows ?? const [] : rows,
        readAt: unread ? last?.readAt : DateTime.now(),
        loading: unread && !failed,
        failed: failed,
      );
      if (!unread) cache.put(mine);
      return stalled ? mine.asAway() : mine;
    });
