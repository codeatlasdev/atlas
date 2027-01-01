/// The profile's GitHub account card: connected, not connected, or the device code to enter.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';

import 'package:atlas_mobile/core/protocol/crew_github.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

class GithubCard extends StatelessWidget {
  const GithubCard({
    super.key,
    required this.status,
    required this.flow,
    required this.loading,
    required this.polling,
    required this.onConnect,
    required this.onDisconnect,
    required this.onCancelFlow,
  });

  final CrewGithubStatus? status;
  final CrewGithubLogin? flow;
  final bool loading;
  final bool polling;
  final VoidCallback onConnect;
  final VoidCallback onDisconnect;
  final VoidCallback onCancelFlow;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Card(
      margin: const EdgeInsets.symmetric(
        horizontal: Space.lg,
        vertical: Space.sm,
      ),
      child: Padding(
        padding: const EdgeInsets.all(Space.lg),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            // i18n-ignore: product or engine name
            Text('GitHub', style: theme.textTheme.titleMedium),
            const SizedBox(height: Space.md),
            if (status == null)
              const Center(child: CircularProgressIndicator.adaptive())
            else if (flow != null)
              _flowView(context, flow!)
            else if (status!.login != null)
              _connectedView(context, status!.login!)
            else
              _notConnectedView(context),
          ],
        ),
      ),
    );
  }

  Widget _connectedView(BuildContext context, String login) {
    return Row(
      children: [
        const Icon(Icons.check_circle_outline, size: 16),
        const SizedBox(width: Space.sm),
        Expanded(
          child: Text(
            context.l10n.mobile_crew_profile_github_card_connected_as(login),
            style: Theme.of(context).textTheme.bodyMedium,
          ),
        ),
        if (!status!.viaApp)
          TextButton(
            onPressed: onDisconnect,
            child: Text(
              context.l10n.mobile_crew_profile_github_card_disconnect,
            ),
          ),
      ],
    );
  }

  Widget _notConnectedView(BuildContext context) {
    return Row(
      children: [
        Expanded(
          child: Text(
            context.l10n.mobile_crew_profile_github_card_not_connected,
            style: Theme.of(context).textTheme.bodyMedium?.copyWith(
              color: Theme.of(context).colorScheme.onSurfaceVariant,
            ),
          ),
        ),
        FilledButton(
          onPressed: loading ? null : onConnect,
          child: loading
              ? const SizedBox(
                  width: Space.lg,
                  height: Space.lg,
                  child: CircularProgressIndicator.adaptive(strokeWidth: 2),
                )
              : Text(context.l10n.mobile_crew_chat_action_connect),
        ),
      ],
    );
  }

  Widget _flowView(BuildContext context, CrewGithubLogin flow) {
    final theme = Theme.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          context.l10n.mobile_crew_profile_github_card_go_enter_code(
            flow.verificationUri,
          ),
          style: theme.textTheme.bodySmall,
        ),
        const SizedBox(height: Space.sm),
        Row(
          children: [
            Text(
              flow.userCode,
              style: theme.textTheme.headlineSmall?.copyWith(
                fontWeight: FontWeight.bold,
                letterSpacing: 2,
              ),
            ),
            const SizedBox(width: Space.sm),
            IconButton(
              icon: const Icon(Icons.copy),
              tooltip: context.l10n.mobile_crew_invite_copy_code,
              onPressed: () {
                Clipboard.setData(ClipboardData(text: flow.userCode));
              },
            ),
          ],
        ),
        if (polling)
          Padding(
            padding: const EdgeInsets.only(top: Space.xs),
            child: Text(
              context.l10n.mobile_crew_chat_github_waiting,
              style: theme.textTheme.bodySmall?.copyWith(
                color: theme.colorScheme.onSurfaceVariant,
              ),
            ),
          ),
        TextButton(
          onPressed: onCancelFlow,
          child: Text(context.l10n.common_action_cancel),
        ),
      ],
    );
  }
}
