/// The sheet that adds an engine account (#1266): a label, and either a subscription (signed in afterwards, in a terminal on
/// the server) or an API key. The server checks a key with the provider before it keeps it; a refusal is said here with
/// its reason and nothing is added. The key is not kept in the app: the field is cleared when the sheet closes.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/accounts/account_text.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/features/crew/ops/engine_signin.dart';

Future<void> showAddAccountSheet(
  BuildContext context,
  WidgetRef ref,
  MacDevice device,
  EngineStatus engine,
) => showModalBottomSheet<void>(
  context: context,
  isScrollControlled: true,
  useSafeArea: true,
  builder: (_) => _AddAccount(device: device, engine: engine, parent: ref),
);

class _AddAccount extends StatefulWidget {
  const _AddAccount({
    required this.device,
    required this.engine,
    required this.parent,
  });
  final MacDevice device;
  final EngineStatus engine;
  final WidgetRef parent;

  @override
  State<_AddAccount> createState() => _AddAccountState();
}

class _AddAccountState extends State<_AddAccount> {
  final _label = TextEditingController();
  final _key = TextEditingController();
  bool _apiKey = false;
  bool _busy = false;
  Object? _error;

  @override
  void dispose() {
    _label.dispose();
    _key.clear();
    _key.dispose();
    super.dispose();
  }

  bool get _ready =>
      !_busy &&
      _label.text.trim().isNotEmpty &&
      (!_apiKey || _key.text.trim().isNotEmpty);

  Future<void> _submit() async {
    final l = context.l10n;
    final nav = Navigator.of(context);
    final messenger = ScaffoldMessenger.of(context);
    final ref = widget.parent;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final made = await addEngineAccount(
        ref,
        widget.device,
        engine: widget.engine.engine,
        label: _label.text,
        apiKey: _apiKey ? _key.text : null,
      );
      _key.clear();
      if (!mounted) return;
      nav.pop();
      // A subscription is signed in where the server keeps it; where crewmates run as their own users it is signed in in
      // each crewmate's own profile instead.
      if (!made.isApiKey && !widget.engine.isolated && ref.context.mounted) {
        await openEngineSignin(
          ref.context,
          ref,
          widget.device,
          widget.engine.engine,
          account: made,
        );
      }
    } on Object catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = accountRefusal(l, e);
      });
      messenger.hideCurrentSnackBar();
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    return Padding(
      padding: EdgeInsets.fromLTRB(
        Space.lg,
        Space.md,
        Space.lg,
        MediaQuery.viewInsetsOf(context).bottom + Space.lg,
      ),
      child: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              l.mobile_crew_accounts_add_title(widget.engine.label),
              style: Theme.of(context).textTheme.titleMedium,
            ),
            const SizedBox(height: Space.md),
            TextField(
              key: const Key('account-label'),
              controller: _label,
              autofocus: true,
              decoration: InputDecoration(
                labelText: l.mobile_crew_accounts_label,
                hintText: l.mobile_crew_accounts_label_hint,
              ),
              onChanged: (_) => setState(() {}),
            ),
            const SizedBox(height: Space.md),
            SegmentedButton<bool>(
              key: const Key('account-kind'),
              segments: [
                ButtonSegment(
                  value: false,
                  label: Text(l.mobile_crew_accounts_kind_subscription),
                ),
                ButtonSegment(
                  value: true,
                  label: Text(l.mobile_crew_accounts_kind_api_key),
                ),
              ],
              selected: {_apiKey},
              onSelectionChanged: (s) => setState(() => _apiKey = s.first),
            ),
            if (_apiKey) ...[
              const SizedBox(height: Space.md),
              TextField(
                key: const Key('account-key'),
                controller: _key,
                obscureText: true,
                autocorrect: false,
                enableSuggestions: false,
                decoration: InputDecoration(
                  labelText: l.mobile_crew_accounts_key,
                  helperText: l.mobile_crew_accounts_key_hint,
                  helperMaxLines: 3,
                ),
                onChanged: (_) => setState(() {}),
              ),
            ],
            if (_error != null) ...[
              const SizedBox(height: Space.md),
              ProblemLine(
                _error!,
                key: const Key('account-error'),
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(color: c.error),
              ),
            ],
            const SizedBox(height: Space.lg),
            Align(
              alignment: AlignmentDirectional.centerEnd,
              child: FilledButton(
                key: const Key('account-submit'),
                onPressed: _ready ? _submit : null,
                child: Text(
                  _busy
                      ? l.mobile_crew_accounts_adding
                      : l.mobile_crew_accounts_add,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
