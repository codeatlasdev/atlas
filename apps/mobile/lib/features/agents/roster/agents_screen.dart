import 'package:material_ui/material_ui.dart';
import 'package:atlas_mobile/features/agents/roster/start_agent.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:go_router/go_router.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/skeleton.dart';
import 'package:atlas_mobile/features/agents/agent_info.dart';
import 'package:atlas_mobile/features/agents/agents_provider.dart';
import 'package:atlas_mobile/features/agents/roster/agent_row_tile.dart';
import 'package:atlas_mobile/features/agents/roster/agents_drawer.dart';
import 'package:atlas_mobile/features/agents/roster/pins.dart';
import 'package:atlas_mobile/features/agents/roster/roster.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/projects/projects_provider.dart';

/// Where the app opens: every agent of every paired computer. Who needs you first, then who works, then the
/// rest, newest first; the pinned ones as faces on top. Everything else is in the drawer.
class AgentsScreen extends ConsumerStatefulWidget {
  const AgentsScreen({super.key});

  @override
  ConsumerState<AgentsScreen> createState() => _AgentsScreenState();
}

class _AgentsScreenState extends ConsumerState<AgentsScreen> {
  /// The filters: a computer's node id and a project's name; null is all.
  String? _computer;
  String? _project;

  /// Families the person opened or closed, by computer and row.
  final _open = <String, bool>{};

  final _search = TextEditingController();

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  Future<void> _refresh(List<MacDevice> devices) async {
    for (final d in devices) {
      // A computer that is away is dialled again; a connected one is asked again.
      if (ref.read(connectionNotifierProvider(d)).value == null) {
        ref.invalidate(connectionNotifierProvider(d));
      }
      ref.invalidate(projectListProvider(d));
      ref.invalidate(agentStatusMapNotifierProvider(d));
    }
    await Future.wait([
      for (final d in devices)
        ref.read(agentsOverviewProvider(d).notifier).refresh(),
    ]);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final listed = ref.watch(crewDevicesProvider);
    final devices = [
      for (final d in listed.value ?? const <MacDevice>[])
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
    final computer = devices.any((d) => d.nodeId == _computer)
        ? _computer
        : null;
    final project = projects.contains(_project) ? _project : null;
    final shown = [
      for (final m in computers)
        if (computer == null || m.device.nodeId == computer) m,
    ];
    final away = {
      for (final m in shown)
        if (m.away) m.device.nodeId,
    };
    // A crew server reached through a computer has crewmates and nothing else.
    final servers = [
      for (final d in listed.value ?? const <MacDevice>[])
        if (d.via != null && (computer == null || d.via?.nodeId == computer)) d,
    ];
    final rows = [
      for (final d in servers)
        for (final m in ref.watch(crewProvider(d)).value?.crewmates ?? const [])
          if (!m.isArchived) crewRow(d, m),
      for (final m in shown)
        for (final r in m.rows)
          if (project == null ||
              r.project == project ||
              r.kind == AgentKind.crew)
            r,
    ]..sort(compareRows);
    final query = _search.text.trim().toLowerCase();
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
    final all = families([
      for (final r in found)
        if (!pinned.contains(r)) r,
    ]);
    // A computer whose Atlas predates the one list: its chats are not here, and an update brings them.
    final old = [
      for (final m in shown)
        if (!m.away &&
            (ref.watch(hostInfoProvider(m.device)).value?.hasOneAgent ??
                    true) ==
                false)
          m.device,
    ];
    final live = [
      for (final m in shown)
        if (!m.away && !m.loading) m.device,
    ];
    // Nothing listed because no computer connected can list its chats: never "no agents".
    final allOld = old.isNotEmpty && old.length == live.length;
    final unread = [
      for (final m in shown)
        if (m.failed) m.device.name,
    ];
    final loading = !listed.hasValue || shown.any((m) => m.loading);

    final children = <Widget>[
      if (pinned.isNotEmpty)
        _pad(
          Wrap(
            children: [
              for (final r in pinned)
                PinnedFace(
                  r,
                  key: ValueKey('pin-${rowKey(r)}'),
                  away: away.contains(r.device.nodeId),
                ),
            ],
          ),
        ),
      for (final m in shown)
        if (m.away)
          _pad(
            Padding(
              padding: const EdgeInsets.only(top: Space.sm),
              child: Row(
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
                      style: Theme.of(context).textTheme.bodySmall!
                          .copyWith(color: c.muted),
                    ),
                  ),
                ],
              ),
            ),
          ),
      // Connected and a read did not answer: what is listed may be old. With nothing listed the middle says it.
      if (rows.isNotEmpty && shown.any((m) => m.failed))
        _pad(
          Padding(
            padding: const EdgeInsets.only(top: Space.sm),
            child: Row(
              children: [
                Icon(Icons.sync_problem_rounded, size: 14, color: c.warning),
                const SizedBox(width: Space.sm),
                Expanded(
                  child: Text(
                    l.mobile_agents_tab_not_updated,
                    style: Theme.of(context).textTheme.bodySmall!
                        .copyWith(color: c.muted),
                  ),
                ),
                TextButton(
                  onPressed: () => _refresh(devices),
                  child: Text(l.mobile_crew_run_retry),
                ),
              ],
            ),
          ),
        ),
      for (final d in rows.isEmpty && allOld ? const <MacDevice>[] : old)
        _pad(
          Padding(
            padding: const EdgeInsets.only(top: Space.sm),
            child: Text(
              l.mobile_chat_list_update(d.name),
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.muted),
            ),
          ),
        ),
    ];
    Widget tile(AgentRow row, [Widget? trailing]) => AgentRowTile(
      row,
      key: ValueKey('agent-${row.device.nodeId}-${row.pane}'),
      away: away.contains(row.device.nodeId),
      showProject: projects.length > 1 && project == null,
      trailing: trailing,
    );
    for (final family in all) {
      final (row, helpers) = family;
      if (helpers.isEmpty) {
        children.add(tile(row));
        continue;
      }
      final key = rowKey(row);
      final waiting = helpers.any((h) => h.group == AgentGroup.needsYou);
      // Folded, unless one of them waits for the person or the search found it.
      final open = query.isNotEmpty || (_open[key] ?? waiting);
      children.add(
        tile(
          row,
          _Fold(
            helpers,
            open: open,
            onTap: () => setState(() => _open[key] = !open),
          ),
        ),
      );
      if (open) {
        children.addAll([
          for (final helper in helpers)
            Padding(
              padding: const EdgeInsets.only(left: Space.xxl),
              child: tile(helper),
            ),
        ]);
      }
    }
    if (query.isNotEmpty && found.isEmpty && rows.isNotEmpty) {
      children.add(
        _pad(
          Padding(
            padding: const EdgeInsets.only(top: Space.xl),
            child: Text(
              l.mobile_agents_tab_no_match(_search.text.trim()),
              textAlign: TextAlign.center,
              style: Theme.of(context).textTheme.bodyMedium!
                  .copyWith(color: c.muted),
            ),
          ),
        ),
      );
    }
    final Widget? state = rows.isNotEmpty
        ? null
        : loading
        ? const ListSkeleton()
        : devices.isEmpty
        ? EmptyState(
            title: l.mobile_agents_tab_no_computer,
            message: l.mobile_agents_tab_pair_first,
            action: FilledButton(
              onPressed: () => context.push('/pair'),
              child: Text(l.mobile_chat_list_pair),
            ),
          )
        : unread.isNotEmpty
        ? EmptyState(
            title: l.mobile_agents_tab_not_updated,
            message: listAnd(l, unread),
            action: FilledButton(
              onPressed: () => _refresh(devices),
              child: Text(l.mobile_crew_run_retry),
            ),
          )
        : allOld
        ? EmptyState(
            title: l.mobile_chat_list_update_title,
            message: [for (final d in old) l.mobile_chat_list_update(d.name)]
                .join('\n'),
            action: FilledButton(
              onPressed: () => startAgent(context, live),
              child: Text(l.mobile_chat_start_title),
            ),
          )
        : EmptyState(
            title: live.isEmpty
                ? l.mobile_chat_list_unreachable(
                    listAnd(l, [for (final d in devices) d.name]),
                  )
                : l.mobile_agents_agent_hub_screen_no_agents_yet,
            message: live.isEmpty
                ? l.mobile_chat_list_unreachable_message
                : l.mobile_chat_list_none_running(
                    listAnd(l, [for (final d in live) d.name]),
                  ),
            action: FilledButton(
              onPressed: live.isEmpty
                  ? () => _refresh(devices)
                  : () => startAgent(context, live),
              child: Text(
                live.isEmpty
                    ? l.mobile_crew_run_retry
                    : l.mobile_chat_start_title,
              ),
            ),
          );
    return Scaffold(
      drawer: AgentsDrawer(
        computers: {for (final d in devices) d.nodeId: d.name},
        computer: computer,
        onComputer: (v) => setState(() => _computer = v),
        projects: projects,
        project: project,
        onProject: (v) => setState(() => _project = v),
      ),
      body: SafeArea(
        child: Column(
          children: [
            const AgentsHeader(),
            Expanded(
              child: RefreshIndicator(
                color: c.accent,
                onRefresh: () => _refresh(devices),
                child: ListView.builder(
                  physics: const AlwaysScrollableScrollPhysics(),
                  keyboardDismissBehavior:
                      ScrollViewKeyboardDismissBehavior.onDrag,
                  padding: const EdgeInsets.only(bottom: Space.lg),
                  itemCount: children.length + (state == null ? 0 : 1),
                  itemBuilder: (_, i) => i < children.length
                      ? children[i]
                      : SizedBox(height: 420, child: state),
                ),
              ),
            ),
            _pad(
              Padding(
                padding: const EdgeInsets.symmetric(vertical: Space.sm),
                child: TextField(
                  controller: _search,
                  textInputAction: TextInputAction.search,
                  onChanged: (v) {
                    // @ is "start a chat", not a word to look for.
                    if (v == '@' && live.isNotEmpty) {
                      _search.clear();
                      FocusScope.of(context).unfocus();
                      startAgent(context, live);
                    }
                    setState(() {});
                  },
                  decoration: InputDecoration(
                    hintText: l.mobile_agents_tab_search,
                    hintMaxLines: 2,
                    prefixIcon: const Icon(Icons.search_rounded),
                    border: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(28),
                      borderSide: BorderSide(color: c.border),
                    ),
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  static Widget _pad(Widget child) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: Space.lg),
    child: child,
  );
}

/// How many agents this one started, which opens them. Said in full to a screen reader and on a long press.
class _Fold extends StatelessWidget {
  const _Fold(this.helpers, {required this.open, required this.onTap});
  final List<AgentRow> helpers;
  final bool open;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final needs = helpers.where((h) => h.group == AgentGroup.needsYou).length;
    final working = helpers.where((h) => h.group == AgentGroup.working).length;
    final color = needs > 0 ? c.warning : c.muted;
    final said = [
      l.mobile_chat_list_helpers(helpers.length),
      if (needs > 0) l.mobile_chat_list_need_you(needs),
      if (working > 0) l.mobile_agents_tab_count_working(working),
    ].join(' · ');
    return Tooltip(
      message: said,
      child: Semantics(
        button: true,
        label: said,
        excludeSemantics: true,
        onTap: onTap,
        child: InkWell(
          borderRadius: BorderRadius.circular(Space.radiusSm),
          onTap: onTap,
          child: ConstrainedBox(
            constraints: const BoxConstraints(minWidth: 48, minHeight: 56),
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                Icon(
                  open ? Icons.expand_less_rounded : Icons.expand_more_rounded,
                  size: 18,
                  color: color,
                ),
                Text(
                  '${helpers.length}',
                  style: Theme.of(context).textTheme.labelSmall!
                      .copyWith(color: color),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
