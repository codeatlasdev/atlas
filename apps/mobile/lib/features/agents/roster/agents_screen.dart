import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/skeleton.dart';
import 'package:atlas_mobile/features/agents/agents_provider.dart';
import 'package:atlas_mobile/features/agents/roster/agent_row_tile.dart';
import 'package:atlas_mobile/features/agents/roster/agents_drawer.dart';
import 'package:atlas_mobile/features/agents/roster/old_chats.dart';
import 'package:atlas_mobile/features/agents/roster/start_agent.dart';
import 'package:atlas_mobile/features/agents/roster/roster.dart';
import 'package:atlas_mobile/features/agents/roster/roster_view.dart';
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
    final query = _search.text.trim();
    final v = RosterView.watch(
      ref,
      l,
      computer: _computer,
      project: _project,
      query: query.toLowerCase(),
    );
    final Widget? state = v.rows.isNotEmpty
        ? null
        : v.loading
        ? const ListSkeleton()
        : RosterEmpty(v, onRetry: () => _refresh(v.devices));
    final old = oldChatResults(
      context,
      ref,
      devices: v.live,
      rows: v.rows,
      query: query,
    );
    final children = <Widget>[
      ...rosterNotices(context, v, onRetry: () => _refresh(v.devices)),
      ..._families(v, searching: query.isNotEmpty),
      if (query.isNotEmpty &&
          v.found.isEmpty &&
          old.found.isEmpty &&
          v.rows.isNotEmpty)
        NoMatch(query),
      ...old.found,
      ...old.notes,
    ];
    return Scaffold(
      drawer: AgentsDrawer(
        computers: {for (final d in v.devices) d.nodeId: d.name},
        computer: v.computer,
        onComputer: (d) => setState(() => _computer = d),
        projects: v.projects,
        project: v.project,
        onProject: (p) => setState(() => _project = p),
      ),
      body: SafeArea(
        child: Column(
          children: [
            AgentsHeader(
              onNew: v.live.isEmpty ? null : () => startAgent(context, v.live),
            ),
            Expanded(
              child: RefreshIndicator(
                color: c.accent,
                onRefresh: () => _refresh(v.devices),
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
            RosterSearch(
              controller: _search,
              live: v.live,
              onChanged: () => setState(() {}),
            ),
          ],
        ),
      ),
    );
  }

  /// Each agent's row, its helpers under it.
  List<Widget> _families(RosterView v, {required bool searching}) {
    Widget tile(AgentRow row, [Widget? trailing]) => AgentRowTile(
      row,
      key: ValueKey('agent-${row.device.nodeId}-${row.pane}'),
      away: v.away.contains(row.device.nodeId),
      showProject: v.projects.length > 1 && v.project == null,
      trailing: trailing,
    );
    return [
      for (final (row, helpers) in v.families)
        if (helpers.isEmpty)
          tile(row)
        else ...[
          tile(
            row,
            _Fold(
              helpers,
              open: _isOpen(row, helpers, searching),
              onTap: () => setState(
                () => _open[rowKey(row)] = !_isOpen(row, helpers, searching),
              ),
            ),
          ),
          if (_isOpen(row, helpers, searching))
            for (final helper in helpers)
              Padding(
                padding: const EdgeInsets.only(left: Space.xxl),
                child: tile(helper),
              ),
        ],
    ];
  }

  /// Folded, unless one of them waits for the person or a search found it.
  bool _isOpen(AgentRow row, List<AgentRow> helpers, bool searching) =>
      searching ||
      (_open[rowKey(row)] ??
          helpers.any((h) => h.group == AgentGroup.needsYou));
}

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
