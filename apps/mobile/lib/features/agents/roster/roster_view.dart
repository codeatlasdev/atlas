import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/agent_info.dart';
import 'package:atlas_mobile/features/agents/roster/agent_row_tile.dart';
import 'package:atlas_mobile/features/agents/roster/pins.dart';
import 'package:atlas_mobile/features/agents/roster/roster.dart';
import 'package:atlas_mobile/features/agents/roster/start_agent.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';

/// What the list shows, out of every computer, the chosen filters and the words searched for.
class RosterView {
  const RosterView({
    required this.devices,
    required this.computer,
    required this.project,
    required this.projects,
    required this.shown,
    required this.rows,
    required this.found,
    required this.pinned,
    required this.families,
    required this.old,
    required this.versions,
    required this.live,
    required this.listed,
  });

  factory RosterView.watch(
    WidgetRef ref,
    AppLocalizations l, {
    required String? computer,
    required String? project,
    required String query,
  }) {
    final listed = ref.watch(crewDevicesProvider);
    final all = listed.value ?? const <MacDevice>[];
    final devices = [
      for (final d in all)
        if (d.via == null) d,
    ];
    final computers = [
      for (final d in devices) ref.watch(computerAgentsProvider(d)),
    ];
    final projects = {
      for (final m in computers)
        for (final r in m.rows) ?r.project,
    }.toList()..sort();
    // A filter whose computer or project is gone says nothing: it is dropped.
    final chosen = devices.any((d) => d.nodeId == computer) ? computer : null;
    final within = projects.contains(project) ? project : null;
    final shown = [
      for (final m in computers)
        if (chosen == null || m.device.nodeId == chosen) m,
    ];
    final rows = [
      // A crew server reached through a computer has crewmates and nothing else.
      for (final d in all)
        if (d.via != null && (chosen == null || d.via?.nodeId == chosen))
          for (final m
              in ref.watch(crewProvider(d)).value?.crewmates ?? const [])
            if (!m.isArchived) crewRow(d, m),
      for (final m in shown)
        for (final r in m.rows)
          if (within == null || r.project == within || r.kind == AgentKind.crew)
            r,
    ]..sort(compareRows);
    final pins = ref.watch(pinsProvider);
    final found = [
      for (final r in rows)
        if (query.isEmpty ||
            [
              rowTitle(l, r),
              ?r.said,
              ?r.now,
              ?r.project,
              r.device.name,
            ].any((s) => s.toLowerCase().contains(query)))
          r,
    ];
    // A search looks at every row; else the pinned ones are faces and not rows too.
    final pinned = [
      if (query.isEmpty)
        for (final r in found)
          if (pins.contains(rowKey(r))) r,
    ];
    return RosterView(
      devices: devices,
      computer: chosen,
      project: within,
      projects: projects,
      shown: shown,
      rows: rows,
      found: found,
      pinned: pinned,
      families: familiesOf([
        for (final r in found)
          if (!pinned.contains(r)) r,
      ]),
      versions: {
        for (final m in shown)
          m.device.nodeId: ?ref
              .watch(hostInfoProvider(m.device))
              .value
              ?.version,
      },
      // A computer whose Atlas predates the one list: its chats are not here, and an update brings them.
      old: [
        for (final m in shown)
          if (!m.away &&
              (ref.watch(hostInfoProvider(m.device)).value?.hasOneAgent ??
                      true) ==
                  false)
            m.device,
      ],
      live: [
        for (final m in shown)
          if (!m.away && !m.loading) m.device,
      ],
      listed: listed.hasValue,
    );
  }

  final List<MacDevice> devices;
  final String? computer;
  final String? project;
  final List<String> projects;
  final List<ComputerAgents> shown;
  final List<AgentRow> rows;
  final List<AgentRow> found;
  final List<AgentRow> pinned;
  final List<(AgentRow, List<AgentRow>)> families;
  final List<MacDevice> old;
  final Map<String, String> versions;
  final List<MacDevice> live;
  final bool listed;

  Set<String> get away => {
    for (final m in shown)
      if (m.away) m.device.nodeId,
  };

  /// Nothing listed because no computer connected can list its chats: never "no agents".
  bool get allOld => old.isNotEmpty && old.length == live.length;
  List<String> get unread => [
    for (final m in shown)
      if (m.failed) m.device.name,
  ];
  bool get loading => !listed || shown.any((m) => m.loading);
}

Widget _pad(Widget child) => Padding(
  padding: const EdgeInsets.symmetric(horizontal: Space.lg),
  child: child,
);

/// What a computer with an older Atlas does not have, which version it has and what to do.
String _missing(AppLocalizations l, RosterView v, MacDevice d) =>
    l.mobile_chat_list_missing(d.name, v.versions[d.nodeId] ?? '?');

/// Over the rows: the pinned faces, who is away, what may be old and what needs an update.
List<Widget> rosterNotices(
  BuildContext context,
  RosterView v, {
  required VoidCallback onRetry,
}) {
  final l = context.l10n;
  final c = AtlasColors.of(context);
  final away = v.away;
  final small = Theme.of(context).textTheme.bodySmall!.copyWith(color: c.muted);
  Widget line(Widget child) => _pad(
    Padding(
      padding: const EdgeInsets.only(top: Space.sm),
      child: child,
    ),
  );
  return [
    if (v.pinned.isNotEmpty)
      _pad(
        Wrap(
          children: [
            for (final r in v.pinned)
              PinnedFace(
                r,
                key: ValueKey('pin-${rowKey(r)}'),
                away: away.contains(r.device.nodeId),
              ),
          ],
        ),
      ),
    for (final m in v.shown)
      if (m.away)
        line(
          Row(
            children: [
              Icon(Icons.cloud_off_rounded, size: 14, color: c.warning),
              const SizedBox(width: Space.sm),
              Expanded(
                child: Text(
                  m.readAt == null
                      ? l.mobile_agents_tab_away(m.device.name)
                      : l.mobile_agents_tab_away_since(
                          m.device.name,
                          agoText(l, m.readAt!.millisecondsSinceEpoch),
                        ),
                  style: small,
                ),
              ),
            ],
          ),
        ),
    // Connected and a read did not answer: what is listed may be old. With nothing listed the middle says it.
    if (v.rows.isNotEmpty && v.shown.any((m) => m.failed))
      line(
        Row(
          children: [
            Icon(Icons.sync_problem_rounded, size: 14, color: c.warning),
            const SizedBox(width: Space.sm),
            Expanded(
              child: Text(l.mobile_agents_tab_not_updated, style: small),
            ),
            TextButton(
              onPressed: onRetry,
              child: Text(l.mobile_crew_run_retry),
            ),
          ],
        ),
      ),
    for (final d in v.rows.isEmpty && v.allOld ? const <MacDevice>[] : v.old)
      line(Text(_missing(l, v, d), style: small)),
  ];
}

/// Why nothing is listed, and what to do about it.
class RosterEmpty extends StatelessWidget {
  const RosterEmpty(this.view, {super.key, required this.onRetry});
  final RosterView view;
  final VoidCallback onRetry;

  Widget _state(String title, String message, String button, VoidCallback go) =>
      EmptyState(
        title: title,
        message: message,
        action: FilledButton(onPressed: go, child: Text(button)),
      );

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final v = view;
    if (v.devices.isEmpty) {
      return _state(
        l.mobile_agents_tab_no_computer,
        l.mobile_agents_tab_pair_first,
        l.mobile_chat_list_pair,
        () => context.push('/pair'),
      );
    }
    if (v.unread.isNotEmpty) {
      return _state(
        l.mobile_agents_tab_not_updated,
        listAnd(l, v.unread),
        l.mobile_crew_run_retry,
        onRetry,
      );
    }
    if (v.allOld) {
      return _state(
        l.mobile_chat_list_update_title,
        [for (final d in v.old) _missing(l, v, d)].join('\n'),
        l.mobile_chat_start_title,
        () => startAgent(context, v.live),
      );
    }
    if (v.live.isEmpty) {
      return _state(
        l.mobile_chat_list_unreachable(
          listAnd(l, [for (final d in v.devices) d.name]),
        ),
        l.mobile_chat_list_unreachable_message,
        l.mobile_crew_run_retry,
        onRetry,
      );
    }
    return _state(
      l.mobile_agents_agent_hub_screen_no_agents_yet,
      l.mobile_chat_list_none_running(
        listAnd(l, [for (final d in v.live) d.name]),
      ),
      l.mobile_chat_start_title,
      () => startAgent(context, v.live),
    );
  }
}

class NoMatch extends StatelessWidget {
  const NoMatch(this.query, {super.key});
  final String query;

  @override
  Widget build(BuildContext context) => _pad(
    Padding(
      padding: const EdgeInsets.only(top: Space.xl),
      child: Text(
        context.l10n.mobile_agents_tab_no_match(query),
        textAlign: TextAlign.center,
        style: Theme.of(context).textTheme.bodyMedium!
            .copyWith(color: AtlasColors.of(context).muted),
      ),
    ),
  );
}

/// The box at the bottom: words narrow the list, "@" starts a chat.
class RosterSearch extends StatelessWidget {
  const RosterSearch({
    super.key,
    required this.controller,
    required this.live,
    required this.onChanged,
  });
  final TextEditingController controller;
  final List<MacDevice> live;
  final VoidCallback onChanged;

  @override
  Widget build(BuildContext context) => _pad(
    Padding(
      padding: const EdgeInsets.symmetric(vertical: Space.sm),
      child: TextField(
        controller: controller,
        textInputAction: TextInputAction.search,
        onChanged: (v) {
          // @ is "start a chat", not a word to look for.
          if (v == '@' && live.isNotEmpty) {
            controller.clear();
            FocusScope.of(context).unfocus();
            startAgent(context, live);
          }
          onChanged();
        },
        decoration: InputDecoration(
          hintText: context.l10n.mobile_agents_tab_search,
          hintMaxLines: 2,
          prefixIcon: const Icon(Icons.search_rounded),
          border: OutlineInputBorder(
            borderRadius: BorderRadius.circular(28),
            borderSide: BorderSide(color: AtlasColors.of(context).border),
          ),
        ),
      ),
    ),
  );
}
