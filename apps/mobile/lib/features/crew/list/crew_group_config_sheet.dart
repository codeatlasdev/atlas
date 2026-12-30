/// What a crew group carries for its members (#805), edited from the group's header on the Crew tab: the
/// instructions every member reads before its role, the secrets every member's agent gets (names only: the server
/// never sends a value back, and a secret is sent after Face ID like the one a card asks for) and the defaults a
/// crewmate created in the group starts from. Existing members keep their settings.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/auth/device_auth.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/features/crew/crew_groups.dart';
import 'package:atlas_mobile/features/crew/crew_secrets.dart';

/// The longest instructions hostd accepts (characters).
const maxGroupInstructions = 10000;

/// An environment variable name, the only kind of secret name hostd accepts.
final _secretName = RegExp(r'^[A-Za-z_][A-Za-z0-9_]{0,127}$');
const _authorKinds = {
  'owner',
  'member',
  'collaborator',
  'contributor',
  'anyone',
};

Future<void> showCrewGroupConfig(
  BuildContext context, {
  required MacDevice device,
  required CrewGroup group,
}) => showModalBottomSheet<void>(
  context: context,
  isScrollControlled: true,
  useSafeArea: true,
  builder: (_) => CrewGroupConfigSheet(device: device, group: group),
);

class CrewGroupConfigSheet extends ConsumerStatefulWidget {
  const CrewGroupConfigSheet({
    super.key,
    required this.device,
    required this.group,
  });
  final MacDevice device;
  final CrewGroup group;

  @override
  ConsumerState<CrewGroupConfigSheet> createState() => _State();
}

class _State extends ConsumerState<CrewGroupConfigSheet> {
  final _instructions = TextEditingController();
  final _name = TextEditingController();
  final _value = TextEditingController();
  late final _model = TextEditingController(
    text: widget.group.defaults.engineModel ?? '',
  );
  late final _authors = TextEditingController(
    text: widget.group.defaults.authors.join(', '),
  );
  late String? _mode = widget.group.defaults.mode;
  String _saved = '';
  List<String> _names = const [];

  /// The secrets with their delivery, from a server that has leases; `null` from one that has not (names only).
  List<SecretRow>? _rows;
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    // After the first frame: a load reads the messenger and the strings from the context.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _load();
    });
  }

  @override
  void dispose() {
    for (final c in [_instructions, _name, _value, _model, _authors]) {
      c.dispose();
    }
    super.dispose();
  }

  Future<T?> _guard<T>(Future<T> Function() work) async {
    final messenger = ScaffoldMessenger.of(context);
    final l = context.l10n;
    setState(() => _busy = true);
    try {
      return await work();
    } on Object catch (e) {
      messenger.showSnackBar(
        problemSnackBar(
          explained(l, e, l.mobile_crew_status_group_config_error),
        ),
      );
      return null;
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _load() async {
    await _guard(() async {
      final id = widget.group.id;
      final text = await callGroup(ref, widget.device, 'group_instructions', {
        'id': id,
      });
      final names = await callGroup(ref, widget.device, 'group_secrets', {
        'id': id,
      });
      if (!mounted) return;
      setState(() {
        _saved = _instructions.text = (text['text'] as String?) ?? '';
        _names = [
          for (final n in (names['names'] as List<dynamic>?) ?? const [])
            if (n is String) n,
        ];
        _rows = parseSecretRows(names['secrets']);
      });
    });
  }

  Future<void> _saveInstructions() => _guard(() async {
    await callGroup(ref, widget.device, 'group_instructions_set', {
      'id': widget.group.id,
      'text': _instructions.text,
    });
    if (mounted) setState(() => _saved = _instructions.text);
  });

  Future<void> _refreshNames() async {
    final names = await callGroup(ref, widget.device, 'group_secrets', {
      'id': widget.group.id,
    });
    if (!mounted) return;
    setState(() {
      _names = [
        for (final n in (names['names'] as List<dynamic>?) ?? const [])
          if (n is String) n,
      ];
      _rows = parseSecretRows(names['secrets']);
    });
  }

  /// Revoke one of the group's secrets (`Act`): every member's later read is refused. Restoring is on the computer.
  Future<void> _revokeSecret(String name) => _guard(() async {
    final l = context.l10n;
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        content: Text(l.mobile_crew_secrets_revoke_confirm(name)),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(l.common_action_cancel),
          ),
          TextButton(
            key: const Key('group-secret-revoke-confirm'),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(l.mobile_crew_secrets_revoke(name)),
          ),
        ],
      ),
    );
    if (ok != true) return;
    await callGroup(ref, widget.device, 'crew_secret_revoke', {
      'group': widget.group.id,
      'name': name,
    });
    await _refreshNames();
  });

  String _chips(SecretRow r) {
    final l = context.l10n;
    return [
      r.env ? l.mobile_crew_secrets_env : l.mobile_crew_secrets_lease,
      if (r.revoked) l.mobile_crew_secrets_revoked,
      if (r.allowPrint) l.mobile_crew_secrets_may_print,
      if (r.leases > 0) l.mobile_crew_secrets_in_use(r.leases),
    ].join(' · ');
  }

  Future<void> _setSecret() => _guard(() async {
    final l = context.l10n;
    final name = _name.text.trim();
    // Face ID (or the passcode) before a secret leaves the phone; a phone that cannot ask sends nothing.
    final bool ok;
    try {
      ok = await confirmItsYou(
        context,
        ref,
        l.mobile_crew_status_group_config_secret_confirm(name),
      );
    } on DeviceAuthUnavailable catch (e) {
      throw l.mobile_crew_status_group_config_secret_not_sent(e.message);
    }
    if (!ok) return;
    await callGroup(ref, widget.device, 'group_secret_set', {
      'id': widget.group.id,
      'key': name,
      'value': _value.text,
    });
    _name.clear();
    _value.clear();
    await _refreshNames();
  });

  Future<void> _removeSecret(String name) => _guard(() async {
    await callGroup(ref, widget.device, 'group_secret_delete', {
      'id': widget.group.id,
      'key': name,
    });
    await _refreshNames();
  });

  List<String> get _authorList => [
    for (final a in _authors.text.split(RegExp(r'[\s,]+')))
      if (a.isNotEmpty) a,
  ];

  bool get _authorsOk => _authorList.every(_authorKinds.contains);

  Future<void> _saveDefaults() => _guard(() async {
    final kind = widget.group.defaults.engineKind;
    final defaults = GroupDefaults(
      mode: _mode,
      engineKind: kind,
      engineModel: kind == null ? null : _model.text.trim(),
      authors: _authorList,
    );
    await callGroup(ref, widget.device, 'group_defaults_set', {
      'id': widget.group.id,
      'defaults': defaults.toJson(
        allowFullBypass: ref
            .read(crewSettingsProvider(widget.device))
            .value
            ?.allowFullBypass,
      ),
    });
  });

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    // Read when the defaults are saved: what an old server takes for Bypass.
    ref.watch(crewSettingsProvider(widget.device));
    final c = AtlasColors.of(context);
    final theme = Theme.of(context).textTheme;
    final hint = theme.bodySmall!.copyWith(color: c.muted);
    final inset = MediaQuery.of(context).viewInsets.bottom;
    return Padding(
      padding: EdgeInsets.fromLTRB(
        Space.lg,
        Space.md,
        Space.lg,
        inset + Space.lg,
      ),
      child: SingleChildScrollView(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              l.mobile_crew_status_group_config_title(widget.group.name),
              style: theme.titleMedium,
            ),
            const SizedBox(height: Space.lg),
            Text(
              l.mobile_crew_status_group_config_instructions,
              style: theme.titleSmall,
            ),
            Text(
              l.mobile_crew_status_group_config_instructions_hint,
              style: hint,
            ),
            const SizedBox(height: Space.sm),
            TextField(
              key: const Key('group-instructions'),
              controller: _instructions,
              minLines: 4,
              maxLines: 10,
              maxLength: maxGroupInstructions,
              onChanged: (_) => setState(() {}),
            ),
            Align(
              alignment: Alignment.centerRight,
              child: FilledButton(
                key: const Key('group-instructions-save'),
                onPressed: _busy || _instructions.text == _saved
                    ? null
                    : _saveInstructions,
                child: Text(l.common_action_save),
              ),
            ),
            const SizedBox(height: Space.lg),
            Text(
              l.mobile_crew_status_group_config_secrets,
              style: theme.titleSmall,
            ),
            Text(l.mobile_crew_status_group_config_secrets_hint, style: hint),
            if (_names.isEmpty)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: Space.sm),
                child: Text(
                  l.mobile_crew_status_group_config_secrets_none,
                  style: hint,
                ),
              ),
            for (final n in _names)
              ListTile(
                dense: true,
                contentPadding: EdgeInsets.zero,
                title: Text(n),
                subtitle: switch (_rows
                    ?.where((r) => r.name == n)
                    .firstOrNull) {
                  final r? => Text(_chips(r)),
                  null => null,
                },
                trailing: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    if (_rows != null &&
                        !(_rows!
                                .where((r) => r.name == n)
                                .firstOrNull
                                ?.revoked ??
                            true))
                      IconButton(
                        key: Key('group-secret-revoke-$n'),
                        tooltip: l.mobile_crew_secrets_revoke(n),
                        icon: const Icon(Icons.block_rounded),
                        onPressed: _busy ? null : () => _revokeSecret(n),
                      ),
                    IconButton(
                      tooltip: l.mobile_crew_status_group_config_secret_remove(
                        n,
                      ),
                      icon: const Icon(Icons.delete_outline_rounded),
                      onPressed: _busy ? null : () => _removeSecret(n),
                    ),
                  ],
                ),
              ),
            TextField(
              key: const Key('group-secret-name'),
              controller: _name,
              autocorrect: false,
              decoration: InputDecoration(
                hintText: l.mobile_crew_status_group_config_secret_name,
              ),
              onChanged: (_) => setState(() {}),
            ),
            TextField(
              key: const Key('group-secret-value'),
              controller: _value,
              obscureText: true,
              autocorrect: false,
              enableSuggestions: false,
              decoration: InputDecoration(
                hintText: l.mobile_crew_status_group_config_secret_value,
              ),
              onChanged: (_) => setState(() {}),
            ),
            Align(
              alignment: Alignment.centerRight,
              child: FilledButton(
                key: const Key('group-secret-set'),
                onPressed:
                    _busy ||
                        !_secretName.hasMatch(_name.text.trim()) ||
                        _value.text.isEmpty
                    ? null
                    : _setSecret,
                child: Text(l.mobile_crew_status_group_config_secret_set),
              ),
            ),
            const SizedBox(height: Space.lg),
            Text(
              l.mobile_crew_status_group_config_defaults,
              style: theme.titleSmall,
            ),
            Text(l.mobile_crew_status_group_config_defaults_hint, style: hint),
            const SizedBox(height: Space.sm),
            DropdownButton<String?>(
              key: const Key('group-default-mode'),
              isExpanded: true,
              value: _mode,
              items: [
                DropdownMenuItem(
                  value: null,
                  child: Text(l.mobile_crew_status_group_config_default_none),
                ),
                DropdownMenuItem(
                  value: 'ask',
                  child: Text(l.mobile_crew_mode_ask),
                ),
                DropdownMenuItem(
                  value: 'edits',
                  child: Text(l.mobile_crew_mode_edits),
                ),
                DropdownMenuItem(
                  value: 'bypass',
                  child: Text(l.mobile_crew_mode_bypass),
                ),
              ],
              onChanged: _busy ? null : (v) => setState(() => _mode = v),
            ),
            if (widget.group.defaults.engineKind != null)
              TextField(
                key: const Key('group-default-model'),
                controller: _model,
                autocorrect: false,
                decoration: InputDecoration(
                  hintText: l.mobile_crew_status_group_config_model,
                ),
              ),
            TextField(
              key: const Key('group-default-authors'),
              controller: _authors,
              autocorrect: false,
              decoration: InputDecoration(
                hintText: l.mobile_crew_status_group_config_authors,
                errorText: _authorsOk ? null : _authorKinds.join(', '),
              ),
              onChanged: (_) => setState(() {}),
            ),
            Align(
              alignment: Alignment.centerRight,
              child: FilledButton(
                key: const Key('group-defaults-save'),
                onPressed: _busy || !_authorsOk ? null : _saveDefaults,
                child: Text(l.common_action_save),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
