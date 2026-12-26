/// "Invite someone" on the phone (#1313): the owner picks a role and a time, hostd makes the invite (`invite_create`), and
/// the phone shares the message through the system share sheet or copies the link. Owner only: a member's phone is refused
/// by hostd with a coded reason, shown here.
library;

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';
import 'package:share_plus/share_plus.dart';

import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_people.dart' show CrewRole;
import 'package:atlas_mobile/core/protocol/invite_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/invite/invite_text.dart';
import 'package:atlas_mobile/features/crew/invite/qr_view.dart';
import 'package:atlas_mobile/features/crew/people/people_text.dart'
    show roleLabel;

/// The sheet of the crew server [device]: its crew server's name is [MacDevice.name].
Future<void> showInviteSheet(
  BuildContext context, {
  required MacDevice device,
}) {
  return showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    showDragHandle: true,
    builder: (_) => InviteSheet(device: device),
  );
}

/// What an invite lasts, in seconds, in the order the choice shows them. The default is the second.
const inviteExpiries = [3600, 24 * 3600, 3 * 24 * 3600, 7 * 24 * 3600];

class InviteSheet extends ConsumerStatefulWidget {
  const InviteSheet({super.key, required this.device});
  final MacDevice device;

  @override
  ConsumerState<InviteSheet> createState() => _InviteSheetState();
}

class _InviteSheetState extends ConsumerState<InviteSheet> {
  String _role = 'operator';
  int _expiry = inviteExpiries[1];
  final _name = TextEditingController();
  final _note = TextEditingController();
  bool _busy = false;
  Object? _error;
  InviteCreated? _created;

  @override
  void dispose() {
    _name.dispose();
    _note.dispose();
    super.dispose();
  }

  Future<void> _create() async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final mux = await requireMuxOf(ref, widget.device);
      final name = _name.text.trim();
      final note = _note.text.trim();
      final resp = await mux.call('invite_create', {
        'role': _role,
        'expires_in_s': _expiry,
        if (name.isNotEmpty) 'name': name,
        if (note.isNotEmpty) 'note': note,
      });
      if (resp['ok'] != true) {
        throw InviteRefusal.fromReply(resp);
      }
      final made = InviteCreated.fromJson(
        (resp['data'] as Map).cast<String, dynamic>(),
      );
      if (mounted) setState(() => _created = made);
    } catch (e) {
      if (mounted) setState(() => _error = e);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  String _expiryLabel(AppLocalizations l, int s) => switch (s) {
    3600 => l.mobile_crew_invite_expiry_1h,
    86400 => l.mobile_crew_invite_expiry_24h,
    259200 => l.mobile_crew_invite_expiry_3d,
    _ => l.mobile_crew_invite_expiry_7d,
  };

  String _message(AppLocalizations l, String locale, InviteCreated c) =>
      inviteMessage(
        l,
        role: c.role,
        server: widget.device.name,
        link: c.link,
        when: DateFormat.yMMMd(locale)
            .add_Hm()
            .format(DateTime.fromMillisecondsSinceEpoch(c.expiresAt * 1000)),
        can: c.can,
        cannot: c.cannot,
        owner: c.ownerName,
      );

  void _copy(String text) {
    Clipboard.setData(ClipboardData(text: text));
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(context.l10n.mobile_crew_invite_copied)),
    );
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final locale = Localizations.localeOf(context).toLanguageTag();
    final made = _created;
    return Padding(
      padding: EdgeInsets.only(
        bottom: MediaQuery.of(context).viewInsets.bottom,
      ),
      child: SafeArea(
        child: SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(Space.xl, 0, Space.xl, Space.xl),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                made == null
                    ? l.mobile_crew_invite_title
                    : l.mobile_crew_invite_done_title,
                style: Theme.of(context).textTheme.titleMedium,
              ),
              const SizedBox(height: Space.sm),
              if (made == null) ...[
                Text(
                  l.mobile_crew_invite_description(widget.device.name),
                  style: TextStyle(color: c.muted, height: 1.4),
                ),
                const SizedBox(height: Space.lg),
                Text(l.mobile_crew_invite_role_label),
                const SizedBox(height: Space.xs),
                SegmentedButton<String>(
                  showSelectedIcon: false,
                  segments: [
                    ButtonSegment(
                      value: 'operator',
                      label: Text(roleLabel(l, CrewRole.operator)),
                    ),
                    ButtonSegment(
                      value: 'viewer',
                      label: Text(roleLabel(l, CrewRole.viewer)),
                    ),
                  ],
                  selected: {_role},
                  onSelectionChanged: _busy
                      ? null
                      : (s) => setState(() => _role = s.first),
                ),
                const SizedBox(height: Space.lg),
                TextField(
                  controller: _name,
                  enabled: !_busy,
                  textCapitalization: TextCapitalization.words,
                  decoration: InputDecoration(
                    labelText: l.mobile_crew_invite_name_label,
                    helperText: l.mobile_crew_invite_name_hint,
                  ),
                ),
                const SizedBox(height: Space.md),
                Text(l.mobile_crew_invite_expiry_label),
                const SizedBox(height: Space.xs),
                SegmentedButton<int>(
                  showSelectedIcon: false,
                  segments: [
                    for (final s in inviteExpiries)
                      ButtonSegment(value: s, label: Text(_expiryLabel(l, s))),
                  ],
                  selected: {_expiry},
                  onSelectionChanged: _busy
                      ? null
                      : (s) => setState(() => _expiry = s.first),
                ),
                const SizedBox(height: Space.md),
                TextField(
                  controller: _note,
                  enabled: !_busy,
                  maxLength: 280,
                  maxLines: 2,
                  decoration: InputDecoration(
                    labelText: l.mobile_crew_invite_note_label,
                  ),
                ),
                if (_error != null) ...[
                  const SizedBox(height: Space.sm),
                  Semantics(
                    liveRegion: true,
                    child: ProblemLine(
                      explained(
                        l,
                        _error!,
                        (why) => '${l.mobile_crew_invite_failed_title}: $why',
                      ),
                      style: TextStyle(color: c.error),
                    ),
                  ),
                ],
                const SizedBox(height: Space.lg),
                FilledButton(
                  onPressed: _busy ? null : _create,
                  child: _busy
                      ? const SizedBox.square(
                          dimension: 18,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : Text(
                          _error == null
                              ? l.mobile_crew_invite_create
                              : l.mobile_crew_invite_retry,
                        ),
                ),
              ] else ...[
                Text(
                  l.mobile_crew_invite_single_use(
                    DateFormat.yMMMd(locale).add_Hm().format(
                      DateTime.fromMillisecondsSinceEpoch(
                        made.expiresAt * 1000,
                      ),
                    ),
                  ),
                  style: TextStyle(color: c.muted, height: 1.4),
                ),
                const SizedBox(height: Space.lg),
                Center(
                  child: Semantics(
                    label: l.mobile_crew_invite_qr_label,
                    image: true,
                    child: QrView(data: made.link),
                  ),
                ),
                const SizedBox(height: Space.lg),
                Text(
                  l.mobile_crew_invite_code_label,
                  style: TextStyle(color: c.muted),
                ),
                SelectableText(
                  made.code,
                  style: Theme.of(context).textTheme.titleLarge!.copyWith(
                    fontFamily: monoFamily,
                    fontFamilyFallback: monoFallback,
                    letterSpacing: 1,
                  ),
                ),
                const SizedBox(height: Space.sm),
                Text(
                  l.mobile_crew_invite_server_id_label,
                  style: TextStyle(color: c.muted),
                ),
                SelectableText(
                  made.node,
                  style: Theme.of(context).textTheme.labelSmall!.copyWith(
                    fontFamily: monoFamily,
                    fontFamilyFallback: monoFallback,
                  ),
                ),
                const SizedBox(height: Space.lg),
                FilledButton(
                  onPressed: () => SharePlus.instance.share(
                    ShareParams(
                      text: _message(l, locale, made),
                      subject: l.mobile_crew_invite_share_subject(
                        widget.device.name,
                      ),
                    ),
                  ),
                  child: Text(l.mobile_crew_invite_share),
                ),
                const SizedBox(height: Space.sm),
                OutlinedButton(
                  onPressed: () => _copy(_message(l, locale, made)),
                  child: Text(l.mobile_crew_invite_copy_message),
                ),
                const SizedBox(height: Space.sm),
                Row(
                  children: [
                    Expanded(
                      child: TextButton(
                        onPressed: () => _copy(made.link),
                        child: Text(l.mobile_crew_invite_copy_link),
                      ),
                    ),
                    Expanded(
                      child: TextButton(
                        onPressed: () => _copy(made.code),
                        child: Text(l.mobile_crew_invite_copy_code),
                      ),
                    ),
                  ],
                ),
                TextButton(
                  onPressed: () => setState(() {
                    _created = null;
                    _name.clear();
                    _note.clear();
                  }),
                  child: Text(l.mobile_crew_invite_another),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}
