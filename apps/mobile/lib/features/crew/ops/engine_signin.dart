/// "Sign in here": starts the sign-in terminal of one engine on a crew server and opens it. The one path
/// the settings rows and the task action card share. The terminal runs only that engine's login command
/// (`crew_engine_login`, `Act` scope); typing into it stays behind the terminal screen's Face ID gate.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/accounts/account_text.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart' show errorText;
import 'package:atlas_mobile/core/ui/problem.dart';

/// Opens the sign-in terminal of [engine] on [device]. A refusal (read-only phone, engine not installed,
/// server offline) is shown as the server's own message; nothing opens.
///
/// [account] is an engine account (#1266): its own sign-in is opened, not the default one. Where each crewmate runs as its
/// own Linux user the sign-in is a crewmate's: [crewmate] names it.
Future<void> openEngineSignin(
  BuildContext context,
  WidgetRef ref,
  MacDevice device,
  String engine, {
  EngineAccount? account,
  String? crewmate,
}) async {
  final messenger = ScaffoldMessenger.of(context);
  final router = GoRouter.of(context);
  final l = context.l10n;
  try {
    final login = await startEngineLogin(
      ref,
      device,
      engine,
      account: account?.id,
      crewmate: crewmate,
    );
    await router.push<void>(
      '/terminal',
      extra: {
        'device': device,
        'pty': login.pty,
        'title': account == null
            ? l.mobile_crew_ops_engine_signin_terminal_title(
                engineLabels[engine] ?? engine,
              )
            : l.mobile_crew_accounts_signin_title(
                engineLabels[engine] ?? engine,
                accountName(l, account),
              ),
      },
    );
    // Back from the terminal: the row asks the engine again.
    ref.invalidate(engineStatusProvider(device));
  } catch (e) {
    final raw = errorText(e);
    messenger.showSnackBar(
      problemSnackBar(
        raw.startsWith('forbidden')
            ? l.mobile_crew_ops_engine_signin_phone_may_not_start
            : explained(
                l,
                e,
                l.mobile_crew_ops_engine_signin_couldn_t_open_sign,
              ),
      ),
    );
  }
}
