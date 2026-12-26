/// The engine accounts of a crew server (#1266), in Crew settings: for each engine that takes several (Claude Code, Codex) the
/// accounts it has with their state (a plan at its limit says until when), Sign in for a subscription that needs one, Add
/// account (a subscription to sign in, or an API key the server checks and keeps) and Remove. Each crewmate chooses the
/// accounts it runs on in its own profile.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/accounts/account_text.dart';
import 'package:atlas_mobile/features/crew/accounts/add_account_sheet.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/features/crew/ops/engine_signin.dart';

class EngineAccountsCards extends ConsumerWidget {
  const EngineAccountsCards({super.key, required this.device});
  final MacDevice device;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final engines = ref.watch(engineStatusProvider(device));
    // A server too old to know accounts, or one still loading, shows nothing: the sign-in card above says the rest.
    final rows = engines.value?.where((e) => e.takesAccounts).toList() ?? [];
    return Column(
      children: [
        for (final e in rows) _EngineAccounts(device: device, engine: e),
      ],
    );
  }
}

class _EngineAccounts extends ConsumerWidget {
  const _EngineAccounts({required this.device, required this.engine});
  final MacDevice device;
  final EngineStatus engine;

  Future<void> _remove(
    BuildContext context,
    WidgetRef ref,
    EngineAccount a,
  ) async {
    final l = context.l10n;
    final messenger = ScaffoldMessenger.of(context);
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        content: Text(l.mobile_crew_accounts_remove_confirm(a.label)),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(l.common_action_cancel),
          ),
          FilledButton(
            key: const Key('account-remove-confirm'),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(l.mobile_crew_accounts_remove),
          ),
        ],
      ),
    );
    if (ok != true) return;
    try {
      await removeEngineAccount(ref, device, a.id);
      messenger.showSnackBar(
        SnackBar(content: Text(l.mobile_crew_accounts_removed(a.label))),
      );
    } on Object catch (e) {
      messenger.showSnackBar(problemSnackBar(accountRefusal(l, e)));
    }
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final locale = Localizations.localeOf(context).toString();
    final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
    return AtlasCard(
      key: Key('accounts-${engine.engine}'),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            l.mobile_crew_accounts_title(engine.label),
            style: Theme.of(context).textTheme.bodyLarge!
                .copyWith(fontWeight: FontWeight.w600),
          ),
          Text(
            engine.isolated
                ? l.mobile_crew_accounts_isolated_hint
                : l.mobile_crew_accounts_hint,
            style: Theme.of(context).textTheme.bodyMedium!
                .copyWith(color: c.muted, height: 1.4),
          ),
          const SizedBox(height: Space.sm),
          for (final a in engine.accounts)
            Padding(
              key: Key('account-${a.id}'),
              padding: const EdgeInsets.symmetric(vertical: Space.xs),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    accountName(l, a),
                    style: Theme.of(context).textTheme.bodyLarge!,
                  ),
                  Text(
                    accountStateText(l, locale, a, now),
                    style: Theme.of(context).textTheme.bodySmall!.copyWith(
                      color: a.atLimit(now)
                          ? c.warning
                          : a.state == 'signed_in'
                          ? c.success
                          : a.state == 'needs_signin'
                          ? c.warning
                          : c.muted,
                    ),
                  ),
                  // A wrap: at the largest text size the buttons go under each other, never off the card.
                  Wrap(
                    spacing: Space.sm,
                    children: [
                      if (!a.isApiKey &&
                          !engine.isolated &&
                          a.state == 'needs_signin' &&
                          !a.isDefault)
                        OutlinedButton(
                          key: Key('account-signin-${a.id}'),
                          onPressed: () => openEngineSignin(
                            context,
                            ref,
                            device,
                            engine.engine,
                            account: a,
                          ),
                          child: Text(l.mobile_crew_accounts_sign_in),
                        ),
                      if (!a.isDefault)
                        TextButton(
                          key: Key('account-remove-${a.id}'),
                          onPressed: () => _remove(context, ref, a),
                          child: Text(l.mobile_crew_accounts_remove),
                        ),
                    ],
                  ),
                ],
              ),
            ),
          const SizedBox(height: Space.xs),
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: OutlinedButton(
              key: Key('account-add-${engine.engine}'),
              onPressed: () =>
                  showAddAccountSheet(context, ref, device, engine),
              child: Text(l.mobile_crew_accounts_add),
            ),
          ),
        ],
      ),
    );
  }
}
