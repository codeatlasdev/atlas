import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/roster/agent_row_tile.dart';
import 'package:atlas_mobile/features/inbox/inbox_providers.dart';

/// What the person has not seen: news, and what broke. What waits for them is in the list itself.
int _unseen(WidgetRef ref) =>
    ref.watch(inboxProvider).whereType<ServiceAttention>().length +
    unreadCount(
      ref.watch(recentActivityProvider),
      ref.watch(inboxSeenProvider),
    );

/// The one line over the list: the drawer's button and the name of the screen.
class AgentsHeader extends StatelessWidget {
  const AgentsHeader({super.key, this.onNew});

  /// Starts a chat; null while no computer is connected.
  final VoidCallback? onNew;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: Space.xs),
    child: ConstrainedBox(
      constraints: const BoxConstraints(minHeight: kToolbarHeight),
      child: Row(
        children: [
          const _MenuButton(),
          const SizedBox(width: Space.sm),
          Expanded(
            child: Semantics(
              header: true,
              child: Text(
                context.l10n.mobile_agents_tab_title,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: Theme.of(context).textTheme.titleLarge!
                    .copyWith(color: nameColor(AtlasColors.of(context))),
              ),
            ),
          ),
          if (onNew != null)
            Flexible(
              child: TextButton.icon(
                onPressed: onNew,
                icon: const Icon(Icons.edit_square, size: 18),
                label: Text(
                  context.l10n.mobile_chat_list_new,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ),
        ],
      ),
    ),
  );
}

/// Opens the drawer; it carries the count of what is unseen in there.
class _MenuButton extends ConsumerWidget {
  const _MenuButton();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final unseen = _unseen(ref);
    return Badge(
      isLabelVisible: unseen > 0,
      label: Text('$unseen'),
      offset: const Offset(-6, 6),
      child: const DrawerButton(),
    );
  }
}

/// Everything that is not an agent: projects, notices, the crew, settings, and what the list is narrowed to.
class AgentsDrawer extends ConsumerWidget {
  const AgentsDrawer({
    super.key,
    required this.computers,
    required this.computer,
    required this.onComputer,
    required this.projects,
    required this.project,
    required this.onProject,
  });

  /// Node id to name.
  final Map<String, String> computers;
  final String? computer;
  final void Function(String?) onComputer;
  final List<String> projects;
  final String? project;
  final void Function(String?) onProject;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final unseen = _unseen(ref);
    void close() => Scaffold.of(context).closeDrawer();
    Widget go(IconData icon, String label, String path, {int count = 0}) =>
        ListTile(
          leading: Icon(icon),
          title: Text(label),
          trailing: count > 0 ? Badge(label: Text('$count')) : null,
          onTap: () {
            close();
            context.push(path);
          },
        );
    Widget pick(String label, bool chosen, VoidCallback onTap) => ListTile(
      title: Text(label),
      selected: chosen,
      trailing: chosen ? Icon(Icons.check_rounded, color: c.accent) : null,
      onTap: () {
        onTap();
        close();
      },
    );
    return Drawer(
      backgroundColor: c.raised,
      child: SafeArea(
        child: ListView(
          padding: const EdgeInsets.symmetric(vertical: Space.sm),
          children: [
            go(Icons.folder_outlined, l.mobile_chat_tab_projects, '/'),
            go(
              Icons.notifications_none_rounded,
              l.mobile_ui_floating_tab_bar_inbox,
              '/inbox',
              count: unseen,
            ),
            // i18n-ignore: product or engine name
            go(Icons.groups_outlined, 'Atlas Crew', '/agents/crew'),
            go(Icons.settings_outlined, l.mobile_app_settings, '/settings'),
            if (computers.length > 1) ...[
              const Divider(),
              pick(
                l.mobile_agents_tab_all_computers,
                computer == null,
                () => onComputer(null),
              ),
              for (final e in computers.entries)
                pick(e.value, computer == e.key, () => onComputer(e.key)),
            ],
            if (projects.length > 1) ...[
              const Divider(),
              pick(
                l.mobile_agents_tab_all_projects,
                project == null,
                () => onProject(null),
              ),
              for (final p in projects)
                pick(p, project == p, () => onProject(p)),
            ],
          ],
        ),
      ),
    );
  }
}
