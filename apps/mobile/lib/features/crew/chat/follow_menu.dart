/// Follow a crewmate or a task from the phone (#1315), as the desktop's crewmate menu and task menu do: a member is told
/// how a crewmate's tasks, or one task, end. The owner follows nothing, and a server without channels per person has no
/// such item: nothing is drawn for either.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/features/crew/profile/profile_rows.dart';
import 'package:atlas_mobile/core/ui/problem.dart';

/// Whether the person at this phone is a member who can follow (`member_prefs` says so), and the state of [key].
({bool offered, bool following}) _followState(
  WidgetRef ref,
  MacDevice device,
  String key,
) {
  final prefs = ref.watch(memberPrefsProvider(device)).value;
  return (
    offered: prefs != null && !prefs.owner,
    following: prefs?.isFollowing(key) ?? false,
  );
}

Future<void> _toggle(
  BuildContext context,
  WidgetRef ref,
  MacDevice device,
  String key,
) async {
  final messenger = ScaffoldMessenger.of(context);
  final l = context.l10n;
  try {
    await toggleFollow(ref, device, key);
  } on Object catch (e) {
    messenger.showSnackBar(SnackBar(content: Text(problemLine(l, e))));
  }
}

/// The crewmate's menu item: a row of its profile.
class FollowCrewmateRow extends ConsumerWidget {
  const FollowCrewmateRow({
    super.key,
    required this.device,
    required this.crewmateId,
  });
  final MacDevice device;
  final String crewmateId;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final key = 'crewmate:$crewmateId';
    final s = _followState(ref, device, key);
    if (!s.offered) return const SizedBox.shrink();
    final l = context.l10n;
    return ProfileGroup(
      children: [
        ProfileRow(
          icon: s.following
              ? Icons.notifications_off_outlined
              : Icons.notifications_none_rounded,
          label: s.following
              ? l.mobile_crew_settings_follow_off
              : l.mobile_crew_settings_follow_on,
          onTap: () => _toggle(context, ref, device, key),
        ),
      ],
    );
  }
}

/// The task's menu: a button beside the crewmate's bubble of a task that has not ended, with the one item.
class TaskFollowMenu extends ConsumerWidget {
  const TaskFollowMenu({super.key, required this.device, required this.taskId});
  final MacDevice device;
  final String taskId;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final key = 'task:$taskId';
    final s = _followState(ref, device, key);
    if (!s.offered) return const SizedBox.shrink();
    final l = context.l10n;
    return PopupMenuButton<String>(
      key: Key('task-menu-$taskId'),
      tooltip: l.mobile_crew_settings_task_menu,
      icon: Icon(
        s.following
            ? Icons.notifications_active_rounded
            : Icons.more_horiz_rounded,
        size: 20,
        color: AtlasColors.of(context).muted,
      ),
      onSelected: (_) => _toggle(context, ref, device, key),
      itemBuilder: (_) => [
        PopupMenuItem(
          value: 'follow',
          child: Text(
            s.following
                ? l.mobile_crew_settings_follow_off
                : l.mobile_crew_settings_follow_on,
          ),
        ),
      ],
    );
  }
}
