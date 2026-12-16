/// Where one crewmate sits (#698), edited from its profile: its team (one of its group's), who it reports to (a
/// crewmate of the same group) and its charter. Structure grants nothing: the sheet says so, and the delegation pairs
/// an edge does not imply are policy, written from the computer.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_org_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/crew_groups.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/org/org_calls.dart';

Future<void> showOrgEditSheet(
  BuildContext context, {
  required MacDevice device,
  required String crewmateId,
}) => showModalBottomSheet<void>(
  context: context,
  isScrollControlled: true,
  useSafeArea: true,
  builder: (_) => OrgEditSheet(device: device, crewmateId: crewmateId),
);

class OrgEditSheet extends ConsumerStatefulWidget {
  const OrgEditSheet({
    super.key,
    required this.device,
    required this.crewmateId,
  });
  final MacDevice device;
  final String crewmateId;

  @override
  ConsumerState<OrgEditSheet> createState() => _State();
}

class _State extends ConsumerState<OrgEditSheet> {
  final _mission = TextEditingController();
  final _owns = TextEditingController();
  final _escalation = TextEditingController();
  bool _seeded = false;
  bool _busy = false;

  @override
  void dispose() {
    for (final c in [_mission, _owns, _escalation]) {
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

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final text = Theme.of(context).textTheme;
    final crew = ref.watch(crewProvider(widget.device)).value;
    final me = crew?.crewmates
        .where((m) => m.id == widget.crewmateId)
        .firstOrNull;
    if (crew == null || me == null) return const SizedBox.shrink();
    final groups =
        ref.watch(crewGroupsProvider(widget.device)).value ?? const [];
    final group = groups.where((g) => g.id == me.group).firstOrNull;
    final teams = group?.teams ?? const <CrewTeam>[];
    final managers = [
      for (final m in crew.crewmates)
        if (m.id != me.id && m.group == me.group) m,
    ];
    final org = me.org;
    if (!_seeded) {
      _mission.text = org?.charter?.mission ?? '';
      _owns.text = (org?.charter?.owns ?? const []).join('\n');
      _escalation.text = org?.charter?.escalation ?? '';
      _seeded = true;
    }
    final team = teams.any((t) => t.id == org?.team) ? org!.team! : '';
    final manager = managers.any((m) => m.id == org?.reportsTo)
        ? org!.reportsTo!
        : '';
    return Padding(
      padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
      child: ListView(
        shrinkWrap: true,
        padding: const EdgeInsets.all(Space.lg),
        children: [
          Text(
            l.mobile_crew_org_edit_title(me.name),
            style: text.titleLarge!.copyWith(fontWeight: FontWeight.w600),
          ),
          const SizedBox(height: Space.md),
          DropdownButtonFormField<String>(
            initialValue: team,
            decoration: InputDecoration(
              labelText: l.mobile_crew_org_edit_team,
              helperText: me.group == null
                  ? l.mobile_crew_org_edit_no_group
                  : teams.isEmpty
                  ? l.mobile_crew_org_edit_no_teams
                  : null,
              helperMaxLines: 3,
            ),
            items: [
              DropdownMenuItem(
                value: '',
                child: Text(l.mobile_crew_org_no_team),
              ),
              for (final t in teams)
                DropdownMenuItem(value: t.id, child: Text(t.name)),
            ],
            onChanged: _busy || teams.isEmpty
                ? null
                : (v) => _guard(
                    () => setCrewmateOrg(
                      ref,
                      widget.device,
                      me.id,
                      team: v ?? '',
                    ),
                  ),
          ),
          const SizedBox(height: Space.md),
          DropdownButtonFormField<String>(
            initialValue: manager,
            decoration: InputDecoration(
              labelText: l.mobile_crew_org_edit_reports_to,
              helperText: l.mobile_crew_org_edit_reports_hint,
              helperMaxLines: 4,
            ),
            items: [
              DropdownMenuItem(
                value: '',
                child: Text(l.mobile_crew_org_edit_nobody),
              ),
              for (final m in managers)
                DropdownMenuItem(value: m.id, child: Text(m.name)),
            ],
            onChanged: _busy
                ? null
                : (v) => _guard(
                    () => setCrewmateOrg(
                      ref,
                      widget.device,
                      me.id,
                      reportsTo: v ?? '',
                    ),
                  ),
          ),
          const SizedBox(height: Space.lg),
          Text(
            l.mobile_crew_org_edit_charter,
            style: text.titleSmall!.copyWith(fontWeight: FontWeight.w600),
          ),
          Text(
            l.mobile_crew_org_edit_charter_hint,
            style: text.bodySmall!.copyWith(color: c.muted),
          ),
          TextField(
            controller: _mission,
            minLines: 2,
            maxLines: 4,
            maxLength: maxOrgMission,
            decoration: InputDecoration(
              labelText: l.mobile_crew_org_edit_mission,
            ),
          ),
          TextField(
            controller: _owns,
            minLines: 2,
            maxLines: 5,
            decoration: InputDecoration(labelText: l.mobile_crew_org_edit_owns),
          ),
          TextField(
            controller: _escalation,
            minLines: 2,
            maxLines: 4,
            maxLength: maxOrgEscalation,
            decoration: InputDecoration(
              labelText: l.mobile_crew_org_edit_escalation,
            ),
          ),
          Align(
            alignment: Alignment.centerRight,
            child: FilledButton(
              onPressed: _busy
                  ? null
                  : () => _guard(
                      () => setCrewmateOrg(
                        ref,
                        widget.device,
                        me.id,
                        charter: charterOf(
                          _mission.text,
                          _owns.text,
                          _escalation.text,
                        ),
                      ),
                    ),
              child: Text(l.common_action_save),
            ),
          ),
        ],
      ),
    );
  }
}
