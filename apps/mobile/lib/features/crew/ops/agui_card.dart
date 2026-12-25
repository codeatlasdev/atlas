/// The AG-UI endpoint of a crew server on the phone (#707): whether it listens, and its tokens with Revoke. The
/// endpoint is turned on, moved, and its tokens minted on the computer (the secret of a token is shown once, there).
/// Nothing shows on a crew server that has no AG-UI.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/core/ui/problem.dart';

class AguiCard extends ConsumerWidget {
  const AguiCard({super.key, required this.device});
  final MacDevice device;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final endpoint = ref.watch(aguiProvider(device)).value;
    if (endpoint == null) return const SizedBox.shrink();
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final text = Theme.of(context).textTheme;
    return AtlasCard(
      key: const Key('agui-card'),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Semantics(
            header: true,
            child: Text(
              l.mobile_crew_settings_agui_title,
              style: text.bodyLarge!.copyWith(fontWeight: FontWeight.w600),
            ),
          ),
          const SizedBox(height: Space.xs),
          Text(
            l.mobile_crew_settings_agui_detail,
            style: text.bodyMedium!.copyWith(color: c.muted, height: 1.4),
          ),
          const SizedBox(height: Space.sm),
          Text(
            endpoint.addr == null
                ? l.mobile_crew_settings_agui_off
                : l.mobile_crew_settings_agui_listening(endpoint.addr!),
            key: const Key('agui-status'),
            style: text.bodyMedium!.copyWith(
              fontWeight: FontWeight.w600,
              color: endpoint.addr == null ? c.muted : c.success,
            ),
          ),
          if (endpoint.tokens.isEmpty)
            Padding(
              padding: const EdgeInsets.only(top: Space.sm),
              child: Text(
                l.mobile_crew_settings_agui_no_tokens,
                style: text.bodyMedium!.copyWith(color: c.muted),
              ),
            ),
          for (final t in endpoint.tokens) _TokenRow(device: device, token: t),
        ],
      ),
    );
  }
}

class _TokenRow extends ConsumerWidget {
  const _TokenRow({required this.device, required this.token});
  final MacDevice device;
  final AguiToken token;

  Future<void> _revoke(BuildContext context, WidgetRef ref) async {
    final l = context.l10n;
    final messenger = ScaffoldMessenger.of(context);
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        content: Text(l.mobile_crew_settings_agui_revoke_confirm(token.name)),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(MaterialLocalizations.of(ctx).cancelButtonLabel),
          ),
          TextButton(
            key: const Key('agui-revoke-confirm'),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(l.mobile_crew_settings_agui_revoke),
          ),
        ],
      ),
    );
    if (ok != true) return;
    try {
      await revokeAguiToken(ref, device, token.id);
      messenger.showSnackBar(
        SnackBar(content: Text(l.mobile_crew_settings_agui_revoked)),
      );
    } catch (e) {
      messenger.showSnackBar(SnackBar(content: Text(problemLine(l, e))));
    }
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final text = Theme.of(context).textTheme;
    final used = token.lastUsed == null
        ? l.mobile_crew_settings_agui_never_used
        : MaterialLocalizations.of(context).formatShortDate(
            DateTime.fromMillisecondsSinceEpoch(token.lastUsed! * 1000),
          );
    // At the largest text sizes the button would leave the name a few letters of width: it goes under the text.
    final stacked = MediaQuery.textScalerOf(context).scale(14) > 22;
    final Widget info = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(token.name, style: text.bodyLarge),
        Text(
          '${token.prefix}… · ${token.canAct ? l.mobile_crew_settings_agui_scope_act : l.mobile_crew_settings_agui_scope_read} · $used',
          style: text.bodySmall!.copyWith(color: c.muted),
        ),
        if (token.forEndUsers)
          Text(
            key: Key('agui-end-users-${token.id}'),
            l.mobile_crew_settings_agui_end_users(
              token.endUserStreams!,
              token.endUserRuns!,
            ),
            style: text.bodySmall!.copyWith(color: c.muted),
          ),
      ],
    );
    final Widget button = OutlinedButton(
      key: Key('agui-revoke-${token.id}'),
      onPressed: () => _revoke(context, ref),
      child: Text(l.mobile_crew_settings_agui_revoke),
    );
    return Padding(
      key: Key('agui-token-${token.id}'),
      padding: const EdgeInsets.only(top: Space.sm),
      child: stacked
          ? Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                info,
                const SizedBox(height: Space.xs),
                button,
              ],
            )
          : Row(
              children: [
                Expanded(child: info),
                button,
              ],
            ),
    );
  }
}

/// The profile row of a crewmate that runs on a remote AG-UI agent: its host and how its last run went.
class AguiAgentRow extends ConsumerWidget {
  const AguiAgentRow({
    super.key,
    required this.device,
    required this.crewmateId,
  });
  final MacDevice device;
  final String crewmateId;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final e = ref
        .watch(aguiEngineProvider((device: device, crewmateId: crewmateId)))
        .value;
    if (e == null) return const SizedBox.shrink();
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final host = e.host;
    final line = host == null
        ? l.mobile_crew_settings_agui_agent_unset
        : switch (e.ok) {
            true => l.mobile_crew_settings_agui_agent_ok(host),
            false => l.mobile_crew_settings_agui_agent_failed(
              host,
              e.code ?? '',
            ),
            null => l.mobile_crew_settings_agui_agent_idle(host),
          };
    return Column(
      key: const Key('agui-agent'),
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          l.mobile_crew_settings_agui_agent_label,
          style: Theme.of(context).textTheme.bodyLarge!
              .copyWith(fontWeight: FontWeight.w600),
        ),
        const SizedBox(height: Space.xs),
        Text(
          line,
          style: Theme.of(context).textTheme.bodyMedium!
              .copyWith(color: e.ok == false ? c.error : c.muted),
        ),
      ],
    );
  }
}
