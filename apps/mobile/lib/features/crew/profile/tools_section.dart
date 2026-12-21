/// A crewmate's Tools on its profile (#704): hostd's own tools and the external MCP servers the owner registered, each a
/// switch on this crewmate's own grants (`crewmate_capability_set`). What the crew, a repository or a team refuses stays
/// off and says whose grants did it; definitions of servers and wider grants are the owner's, on the computer. Shown only
/// for a crew server that reports the capability.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_capabilities.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/reply_error.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/features/crew/profile/profile_rows.dart';

class ToolsSection extends ConsumerWidget {
  const ToolsSection({
    super.key,
    required this.device,
    required this.crewmateId,
    required this.crewmateName,
  });

  final MacDevice device;
  final String crewmateId;
  final String crewmateName;

  Future<void> _write(
    BuildContext context,
    WidgetRef ref,
    Map<String, dynamic> args,
  ) async {
    final l = context.l10n;
    final messenger = ScaffoldMessenger.of(context);
    try {
      final mux = await requireMuxOf(ref, device);
      final resp = await mux.call('crewmate_capability_set', args);
      if (resp['ok'] != true) {
        throw StateError(replyError(resp));
      }
    } on Object catch (e) {
      messenger.showSnackBar(
        SnackBar(content: Text(l.mobile_crew_capabilities_failed(_reason(e)))),
      );
    }
    ref.invalidate(
      capabilitiesProvider((device: device, crewmateId: crewmateId)),
    );
  }

  static String _reason(Object e) => e is StateError ? e.message : e.toString();

  /// Whose grants refuse it, in words.
  static String _refusedBy(AppLocalizations l, GrantScope? scope) =>
      switch (scope) {
        'crew' => l.mobile_crew_capabilities_refused_crew,
        'project' => l.mobile_crew_capabilities_refused_project,
        'team' => l.mobile_crew_capabilities_refused_team,
        _ => l.mobile_crew_capabilities_refused_crewmate,
      };

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final caps = ref
        .watch(capabilitiesProvider((device: device, crewmateId: crewmateId)))
        .value;
    if (caps == null) return const SizedBox.shrink();

    Widget row({
      required String name,
      required String label,
      required String? hint,
      required bool value,
      required bool locked,
      required String semantic,
      required ValueChanged<bool> onChanged,
    }) {
      return Padding(
        padding: const EdgeInsets.symmetric(
          horizontal: Space.md,
          vertical: Space.sm,
        ),
        child: Row(
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    label,
                    style: Theme.of(context).textTheme.bodyLarge!
                        .copyWith(color: c.text),
                  ),
                  if (hint != null)
                    Text(
                      hint,
                      key: Key('tools-hint-$name'),
                      style: Theme.of(context).textTheme.bodySmall!
                          .copyWith(color: c.muted),
                    ),
                ],
              ),
            ),
            Semantics(
              label: semantic,
              child: Switch(
                key: Key('tools-switch-$name'),
                value: value,
                onChanged: locked ? null : onChanged,
                activeThumbColor: c.accent,
              ),
            ),
          ],
        ),
      );
    }

    String? toolHint(ToolView t) {
      if (t.core) return l.mobile_crew_capabilities_core(crewmateName);
      if (t.granted) return null;
      if (t.code == 'unreadable') return l.mobile_crew_capabilities_unreadable;
      final why = _refusedBy(l, t.scope);
      return t.reason == null ? why : '$why ${t.reason}';
    }

    String? serverHint(ServerView s) => switch (s.code) {
      'not_granted' => l.mobile_crew_capabilities_not_granted(crewmateName),
      'revoked' => _refusedBy(l, s.scope),
      'unreadable' => l.mobile_crew_capabilities_unreadable,
      'definition' => l.mobile_crew_capabilities_definition,
      'engine' => l.mobile_crew_capabilities_engine(caps.engine),
      'secret' => l.mobile_crew_capabilities_secret(
        crewmateName,
        s.missingSecrets.join(', '),
      ),
      _ =>
        s.granted
            ? s.tools
                  .map(
                    (t) =>
                        '${t.name} (${t.readOnly ? l.mobile_crew_capabilities_tool_reads : l.mobile_crew_capabilities_tool_external})',
                  )
                  .join(', ')
            : null,
    };

    return ProfileGroup(
      title: l.mobile_crew_capabilities_title,
      children: [
        Padding(
          padding: const EdgeInsets.all(Space.md),
          child: Text(
            l.mobile_crew_capabilities_intro(crewmateName),
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
        ),
        for (final t in caps.tools)
          row(
            name: t.name,
            label: t.name,
            hint: toolHint(t),
            value: t.granted,
            locked: t.locked,
            semantic: l.mobile_crew_capabilities_tool_switch(
              crewmateName,
              t.name,
            ),
            onChanged: (on) =>
                _write(context, ref, toolEdit(crewmateId, t.name, on: on)),
          ),
        Padding(
          padding: const EdgeInsets.fromLTRB(
            Space.md,
            Space.md,
            Space.md,
            Space.xs,
          ),
          child: Text(
            l.mobile_crew_capabilities_servers_title,
            style: Theme.of(context).textTheme.bodyMedium!
                .copyWith(fontWeight: FontWeight.w600, color: c.muted),
          ),
        ),
        if (caps.servers.isEmpty)
          Padding(
            padding: const EdgeInsets.all(Space.md),
            child: Text(
              l.mobile_crew_capabilities_servers_empty,
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.muted),
            ),
          ),
        if (caps.servers.isNotEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: Space.md),
            child: Text(
              l.mobile_crew_capabilities_trust_warning(crewmateName),
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.muted),
            ),
          ),
        for (final s in caps.servers)
          row(
            name: s.name,
            label: s.label,
            hint: serverHint(s),
            value: s.granted,
            locked: s.locked,
            semantic: l.mobile_crew_capabilities_server_switch(
              crewmateName,
              s.label,
            ),
            onChanged: (on) =>
                _write(context, ref, serverEdit(crewmateId, s.name, on: on)),
          ),
      ],
    );
  }
}
