/// A group's mission and teams (#698), edited from the organization page: the mission its members read before every
/// task, and its teams (add, rename, delete one with no member). Which crewmate is in which team is set on the
/// crewmate; a team's policy is set on the computer (a phone never writes policy).
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_org_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/crew_groups.dart';
import 'package:atlas_mobile/features/crew/org/org_calls.dart';

Future<void> showOrgTeamsSheet(
  BuildContext context, {
  required MacDevice device,
  required CrewGroup group,
}) => showModalBottomSheet<void>(
  context: context,
  isScrollControlled: true,
  useSafeArea: true,
  builder: (_) => OrgTeamsSheet(device: device, groupId: group.id),
);

class OrgTeamsSheet extends ConsumerStatefulWidget {
  const OrgTeamsSheet({super.key, required this.device, required this.groupId});
  final MacDevice device;
  final String groupId;

  @override
  ConsumerState<OrgTeamsSheet> createState() => _State();
}

class _State extends ConsumerState<OrgTeamsSheet> {
  final _mission = TextEditingController();
  final _name = TextEditingController();
  final _teamMission = TextEditingController();
  bool _seeded = false;
  bool _busy = false;

  @override
  void dispose() {
    for (final c in [_mission, _name, _teamMission]) {
      c.dispose();
    }
    super.dispose();
  }

  Future<void> _guard(Future<void> Function() work) async {
    final messenger = ScaffoldMessenger.of(context);
    final l = context.l10n;
    setState(() => _busy = true);
    try {
      await work();
    } on Object catch (e) {
      messenger.showSnackBar(
        SnackBar(content: Text(l.mobile_crew_org_error(errorText(e)))),
      );
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _rename(CrewTeam t) async {
    final l = context.l10n;
    final c = TextEditingController(text: t.name);
    final name = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(l.common_action_rename),
        content: TextField(
          controller: c,
          autofocus: true,
          maxLength: maxTeamName,
          decoration: InputDecoration(labelText: l.mobile_crew_org_team_name),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: Text(l.common_action_cancel),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, c.text.trim()),
            child: Text(l.common_action_save),
          ),
        ],
      ),
    );
    c.dispose();
    if (name == null || name.isEmpty || name == t.name) return;
    await _guard(() => updateTeam(ref, widget.device, t.id, name: name));
  }

  Future<void> _delete(CrewTeam t) async {
    final l = context.l10n;
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        content: Text(l.mobile_crew_org_team_delete_confirm(t.name)),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(l.common_action_cancel),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(l.common_action_delete),
          ),
        ],
      ),
    );
    if (ok != true) return;
    await _guard(() => deleteTeam(ref, widget.device, t.id));
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final text = Theme.of(context).textTheme;
    final group = ref
        .watch(crewGroupsProvider(widget.device))
        .value
        ?.where((g) => g.id == widget.groupId)
        .firstOrNull;
    if (group == null) return const SizedBox.shrink();
    if (!_seeded) {
      _mission.text = group.mission ?? '';
      _seeded = true;
    }
    return Padding(
      padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
      child: ListView(
        shrinkWrap: true,
        padding: const EdgeInsets.all(Space.lg),
        children: [
          Text(
            l.mobile_crew_org_teams_title(group.name),
            style: text.titleLarge!.copyWith(fontWeight: FontWeight.w600),
          ),
          const SizedBox(height: Space.md),
          TextField(
            controller: _mission,
            maxLines: 3,
            minLines: 2,
            maxLength: maxOrgMission,
            decoration: InputDecoration(
              labelText: l.mobile_crew_org_group_mission,
              helperText: l.mobile_crew_org_group_mission_hint,
              helperMaxLines: 3,
            ),
          ),
          Align(
            alignment: Alignment.centerRight,
            child: FilledButton(
              onPressed: _busy
                  ? null
                  : () => _guard(
                      () => setGroupMission(
                        ref,
                        widget.device,
                        group.id,
                        _mission.text.trim(),
                      ),
                    ),
              child: Text(l.common_action_save),
            ),
          ),
          const SizedBox(height: Space.lg),
          Text(
            l.mobile_crew_org_teams,
            style: text.titleSmall!.copyWith(fontWeight: FontWeight.w600),
          ),
          Text(
            l.mobile_crew_org_teams_hint,
            style: text.bodySmall!.copyWith(color: c.muted),
          ),
          if (group.teams.isEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: Space.sm),
              child: Text(
                l.mobile_crew_org_teams_none,
                style: text.bodyMedium!.copyWith(color: c.muted),
              ),
            ),
          for (final t in group.teams)
            ListTile(
              contentPadding: EdgeInsets.zero,
              title: Text(t.name),
              subtitle: t.members.isNotEmpty
                  ? Text(l.mobile_crew_org_team_delete_blocked)
                  : null,
              trailing: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  IconButton(
                    tooltip: l.common_action_rename,
                    icon: const Icon(Icons.edit_outlined),
                    onPressed: _busy ? null : () => _rename(t),
                  ),
                  IconButton(
                    tooltip: l.common_action_delete,
                    icon: const Icon(Icons.delete_outline_rounded),
                    onPressed: _busy || t.members.isNotEmpty
                        ? null
                        : () => _delete(t),
                  ),
                ],
              ),
            ),
          const SizedBox(height: Space.sm),
          TextField(
            controller: _name,
            maxLength: maxTeamName,
            decoration: InputDecoration(labelText: l.mobile_crew_org_team_name),
            onChanged: (_) => setState(() {}),
          ),
          TextField(
            controller: _teamMission,
            maxLength: maxOrgMission,
            decoration: InputDecoration(
              labelText: l.mobile_crew_org_team_mission,
            ),
          ),
          Align(
            alignment: Alignment.centerRight,
            child: FilledButton(
              onPressed: _busy || _name.text.trim().isEmpty
                  ? null
                  : () => _guard(() async {
                      await createTeam(
                        ref,
                        widget.device,
                        group.id,
                        _name.text.trim(),
                        mission: _teamMission.text.trim(),
                      );
                      _name.clear();
                      _teamMission.clear();
                    }),
              child: Text(l.mobile_crew_org_team_add),
            ),
          ),
        ],
      ),
    );
  }
}
