/// The profile's Secrets section (R8, #705): what the crewmate may read, with how each reaches its agent and whether the
/// owner revoked it. The phone can revoke (`Act` scope, the safe direction); restoring and moving a secret to the
/// environment are the owner's, at the computer. Names and state only: the server never sends a value.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart'
    show HostRefusal;
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/crew_secrets.dart';
import 'package:atlas_mobile/features/crew/profile/profile_rows.dart';

class SecretsSection extends ConsumerStatefulWidget {
  const SecretsSection({
    super.key,
    required this.device,
    required this.crewmateId,
  });
  final MacDevice device;
  final String crewmateId;

  @override
  ConsumerState<SecretsSection> createState() => _State();
}

class _State extends ConsumerState<SecretsSection> {
  ({List<SecretRow> own, List<SecretRow> inherited})? _secrets;
  bool _loading = true;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final mux = await requireMuxOf(ref, widget.device);
      final resp = await mux.call('crewmate_secrets', {
        'id': widget.crewmateId,
      });
      if (!mounted) return;
      setState(
        () => _secrets = resp['ok'] == true
            ? parseCrewmateSecretRows(resp['data'])
            : null,
      );
    } on Object {
      if (mounted) setState(() => _secrets = null);
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _revoke(SecretRow r) async {
    final l = context.l10n;
    final messenger = ScaffoldMessenger.of(context);
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        content: Text(l.mobile_crew_secrets_revoke_confirm(r.name)),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(l.common_action_cancel),
          ),
          TextButton(
            key: const Key('secret-revoke-confirm'),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(l.mobile_crew_secrets_revoke(r.name)),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    try {
      final mux = await requireMuxOf(ref, widget.device);
      final resp = await mux.call('crew_secret_revoke', {
        'crewmate': widget.crewmateId,
        'name': r.name,
      });
      if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
      await _load();
    } on Object catch (e) {
      messenger.showSnackBar(problemSnackBar(e));
    }
  }

  String _chips(SecretRow r) {
    final l = context.l10n;
    return [
      r.env ? l.mobile_crew_secrets_env : l.mobile_crew_secrets_lease,
      if (r.revoked) l.mobile_crew_secrets_revoked,
      if (r.allowPrint) l.mobile_crew_secrets_may_print,
      if (r.leases > 0) l.mobile_crew_secrets_in_use(r.leases),
    ].join(' · ');
  }

  Widget _row(SecretRow r, {required bool editable}) => ListTile(
    dense: true,
    contentPadding: EdgeInsets.zero,
    title: Text(
      r.name,
      style: r.revoked
          ? const TextStyle(decoration: TextDecoration.lineThrough)
          : null,
    ),
    subtitle: Text(
      [_chips(r), if (r.description != null) r.description!].join('\n'),
    ),
    trailing: editable && !r.revoked
        ? IconButton(
            key: Key('secret-revoke-${r.name}'),
            tooltip: context.l10n.mobile_crew_secrets_revoke(r.name),
            icon: const Icon(Icons.block_rounded),
            onPressed: () => _revoke(r),
          )
        : null,
  );

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final hint = Theme.of(context).textTheme.bodySmall!
        .copyWith(color: c.muted);
    final s = _secrets;
    return ProfileSection(
      title: l.mobile_crew_secrets_title,
      child: Padding(
        padding: const EdgeInsets.only(bottom: Space.lg),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (_loading)
              const LinearProgressIndicator()
            else if (s == null)
              Text(l.mobile_crew_secrets_unsupported, style: hint)
            else ...[
              Text(l.mobile_crew_secrets_hint, style: hint),
              if (s.own.isEmpty && s.inherited.isEmpty)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: Space.sm),
                  child: Text(l.mobile_crew_secrets_none, style: hint),
                ),
              for (final r in s.own) _row(r, editable: true),
              if (s.inherited.isNotEmpty) ...[
                Padding(
                  padding: const EdgeInsets.only(top: Space.sm),
                  child: Text(l.mobile_crew_secrets_inherited, style: hint),
                ),
                for (final r in s.inherited) _row(r, editable: false),
              ],
            ],
          ],
        ),
      ),
    );
  }
}
