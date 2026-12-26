/// The engine accounts one crewmate runs on (#1266), in its profile: the accounts it may use in the order it tries them
/// (move one up or down, take one out), what state each is in (a plan at its limit says until when), and the accounts it
/// does not use yet. When one is at its plan limit the crewmate moves to the next. Where each crewmate runs as its own Linux
/// user the sign-in of an account is this crewmate's, so a signed-out subscription offers its sign-in here.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/accounts/account_text.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/features/crew/ops/engine_signin.dart';

/// The ids a crewmate tries, in order: its own list (the accounts that still exist), else every account of the engine.
List<String> accountPool(CrewmateEntry c, List<EngineAccount> accounts) {
  final all = [for (final a in accounts) a.id];
  final own = [
    for (final id in c.engineAccounts ?? const <String>[])
      if (all.contains(id)) id,
  ];
  return own.isEmpty ? all : own;
}

/// What to send as `engine.accounts` for [ids]: an empty list (no setting) when it is every account in the server's order.
List<String> accountsToSave(List<String> ids, List<EngineAccount> accounts) {
  final all = [for (final a in accounts) a.id];
  final same =
      ids.length == all.length &&
      [for (var i = 0; i < ids.length; i++) ids[i] == all[i]].every((x) => x);
  return same ? const [] : ids;
}

class CrewmateAccountsSection extends ConsumerStatefulWidget {
  const CrewmateAccountsSection({
    super.key,
    required this.device,
    required this.crewmate,
  });
  final MacDevice device;
  final CrewmateEntry crewmate;

  @override
  ConsumerState<CrewmateAccountsSection> createState() =>
      _CrewmateAccountsSectionState();
}

class _CrewmateAccountsSectionState
    extends ConsumerState<CrewmateAccountsSection> {
  bool _saving = false;

  CrewmateEngineScope get _scope => (
    device: widget.device,
    // Where crewmates do not run as their own users the sign-in is the server's.
    crewmate: widget.crewmate.hookTaskUnbound ? null : widget.crewmate.id,
  );

  Future<void> _save(
    String engine,
    List<String> ids,
    List<EngineAccount> all,
  ) async {
    final l = context.l10n;
    final messenger = ScaffoldMessenger.of(context);
    setState(() => _saving = true);
    try {
      await setCrewmateAccounts(
        ref,
        widget.device,
        widget.crewmate.id,
        engine,
        accountsToSave(ids, all),
      );
    } on Object catch (e) {
      messenger.showSnackBar(
        problemSnackBar(
          explained(
            l,
            accountRefusal(l, e),
            l.mobile_crew_accounts_saved_failed,
          ),
        ),
      );
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final kind = widget.crewmate.engineKind;
    // Only the engines that take several accounts have the row.
    if (kind == null || !engineLabels.containsKey(kind)) {
      return const SizedBox.shrink();
    }
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final locale = Localizations.localeOf(context).toString();
    final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
    final status = ref.watch(crewmateEngineStatusProvider(_scope));
    final engine = status.value
        ?.where((e) => e.engine == kind && e.takesAccounts)
        .firstOrNull;
    if (engine == null) return const SizedBox.shrink();
    final accounts = engine.accounts;
    final pool = accountPool(widget.crewmate, accounts);
    final byId = {for (final a in accounts) a.id: a};
    final addable = [
      for (final a in accounts)
        if (!pool.contains(a.id)) a,
    ];
    return AtlasCard(
      key: const Key('crewmate-accounts'),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            l.mobile_crew_accounts_profile_title,
            style: Theme.of(context).textTheme.bodyLarge!
                .copyWith(fontWeight: FontWeight.w600),
          ),
          Text(
            accounts.length < 2
                ? l.mobile_crew_accounts_profile_single(engine.label)
                : l.mobile_crew_accounts_profile_hint(widget.crewmate.name),
            style: Theme.of(context).textTheme.bodyMedium!
                .copyWith(color: c.muted, height: 1.4),
          ),
          if (accounts.length > 1) ...[
            const SizedBox(height: Space.sm),
            for (var i = 0; i < pool.length; i++)
              _row(
                context,
                l,
                c,
                locale,
                now,
                engine,
                byId[pool[i]]!,
                pool,
                i,
                accounts,
              ),
            if (addable.isNotEmpty)
              PopupMenuButton<String>(
                key: const Key('account-use-another'),
                enabled: !_saving,
                onSelected: (id) =>
                    _save(engine.engine, [...pool, id], accounts),
                itemBuilder: (_) => [
                  for (final a in addable)
                    PopupMenuItem(
                      value: a.id,
                      child: Text(
                        l.mobile_crew_accounts_use(accountName(l, a)),
                      ),
                    ),
                ],
                child: Padding(
                  padding: const EdgeInsets.symmetric(vertical: Space.sm),
                  child: Text(
                    l.mobile_crew_accounts_use_another,
                    style: Theme.of(context).textTheme.bodyMedium!
                        .copyWith(color: c.warning),
                  ),
                ),
              ),
          ],
        ],
      ),
    );
  }

  Widget _row(
    BuildContext context,
    AppLocalizations l,
    AtlasColors c,
    String locale,
    int now,
    EngineStatus engine,
    EngineAccount a,
    List<String> pool,
    int i,
    List<EngineAccount> accounts,
  ) {
    final name = accountName(l, a);
    return Padding(
      key: Key('pool-${a.id}'),
      padding: const EdgeInsets.symmetric(vertical: Space.xs),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(name, style: Theme.of(context).textTheme.bodyLarge!),
                Text(
                  accountStateText(l, locale, a, now),
                  style: Theme.of(context).textTheme.bodySmall!.copyWith(
                    color: a.atLimit(now) || a.state == 'needs_signin'
                        ? c.warning
                        : a.state == 'signed_in'
                        ? c.success
                        : c.muted,
                  ),
                ),
                if (!a.isApiKey && a.state == 'needs_signin')
                  OutlinedButton(
                    key: Key('pool-signin-${a.id}'),
                    onPressed: () =>
                        openEngineSignin(
                          context,
                          ref,
                          widget.device,
                          engine.engine,
                          account: a,
                          crewmate: _scope.crewmate,
                        ).then(
                          (_) => ref.invalidate(
                            crewmateEngineStatusProvider(_scope),
                          ),
                        ),
                    child: Text(l.mobile_crew_accounts_sign_in),
                  ),
              ],
            ),
          ),
          IconButton(
            key: Key('pool-up-${a.id}'),
            tooltip: l.mobile_crew_accounts_move_up(name),
            icon: const Icon(Icons.arrow_upward_rounded, size: 20),
            onPressed: _saving || i == 0
                ? null
                : () => _save(engine.engine, _moved(pool, i, -1), accounts),
          ),
          IconButton(
            key: Key('pool-down-${a.id}'),
            tooltip: l.mobile_crew_accounts_move_down(name),
            icon: const Icon(Icons.arrow_downward_rounded, size: 20),
            onPressed: _saving || i == pool.length - 1
                ? null
                : () => _save(engine.engine, _moved(pool, i, 1), accounts),
          ),
          IconButton(
            key: Key('pool-out-${a.id}'),
            tooltip: l.mobile_crew_accounts_stop_using(name),
            icon: const Icon(Icons.close_rounded, size: 20),
            onPressed: _saving || pool.length < 2
                ? null
                : () => _save(engine.engine, [
                    for (final id in pool)
                      if (id != a.id) id,
                  ], accounts),
          ),
        ],
      ),
    );
  }
}

List<String> _moved(List<String> ids, int i, int by) {
  final next = [...ids];
  final item = next.removeAt(i);
  next.insert(i + by, item);
  return next;
}
