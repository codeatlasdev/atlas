/// People on a crew server (#1314): the members with their roles and devices, the owner's pending invites, what each role can
/// do, and, for a member who is not the owner, the same list read-only with their own entry first, their devices to give back
/// and Leave this server. Roles are changed and people removed on the computer (hostd refuses both from a phone). The same
/// sections, in the same order, as the People page of a crew server's settings on the desktop.
library;

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_people.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/async_view.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/floating_tab_bar.dart'
    show kFloatingBarScrollPad;
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/invite/invite_sheet.dart';
import 'package:atlas_mobile/features/crew/people/people_provider.dart';
import 'package:atlas_mobile/features/crew/people/people_text.dart';

class CrewPeopleScreen extends ConsumerWidget {
  const CrewPeopleScreen({
    super.key,
    required this.device,
    required this.serverName,
    this.openInvite = showInviteSheet,
  });

  final MacDevice device;

  /// The server's name, for the sentences that say who can change what.
  final String serverName;

  /// Opens the invite sheet of the Invites change; a parameter so a test can see it was asked.
  final Future<void> Function(BuildContext, {required MacDevice device})
  openInvite;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final people = ref.watch(crewPeopleProvider(device));
    return Scaffold(
      appBar: AppBar(title: Text(l.mobile_crew_people_title)),
      body: AsyncView<CrewPeople?>(
        value: people,
        errorTitle: l.mobile_crew_people_error_title,
        onRetry: () => ref.invalidate(crewPeopleProvider(device)),
        data: (p) => p == null
            ? EmptyState(
                title: l.mobile_crew_people_unsupported_title,
                message: l.mobile_crew_people_unsupported_hint(serverName),
              )
            : _People(
                device: device,
                serverName: serverName,
                people: p,
                openInvite: openInvite,
              ),
      ),
    );
  }
}

class _People extends ConsumerStatefulWidget {
  const _People({
    required this.device,
    required this.serverName,
    required this.people,
    required this.openInvite,
  });
  final MacDevice device;
  final String serverName;
  final CrewPeople people;
  final Future<void> Function(BuildContext, {required MacDevice device})
  openInvite;

  @override
  ConsumerState<_People> createState() => _PeopleState();
}

class _PeopleState extends ConsumerState<_People> {
  /// Ids (devices, invites, `leave`) with an action in flight.
  final _busy = <String>{};

  CrewPeople get _p => widget.people;

  /// Runs [action] as `key`, one at a time; whether it worked (a failure is shown, with the server's own words).
  Future<bool> _run(
    String key,
    Future<void> Function() action,
    String? done,
  ) async {
    if (!_busy.add(key)) return false;
    setState(() {});
    final messenger = ScaffoldMessenger.of(context);
    try {
      await action();
      if (done != null) messenger.showSnackBar(SnackBar(content: Text(done)));
      return true;
    } catch (e) {
      messenger.showSnackBar(
        SnackBar(content: Text(e is StateError ? e.message : '$e')),
      );
      return false;
    } finally {
      if (mounted) {
        _busy.remove(key);
        setState(() {});
      }
    }
  }

  Future<bool> _confirm(String title, String body, String action) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(title),
        content: Text(body),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(MaterialLocalizations.of(ctx).cancelButtonLabel),
          ),
          TextButton(
            key: const Key('people-confirm'),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(action),
          ),
        ],
      ),
    );
    return ok == true;
  }

  Future<void> _revokeDevice(Person who, PersonDevice d) async {
    final l = context.l10n;
    final title = d.name.isEmpty ? d.nodeId.substring(0, 8) : d.name;
    final mine = who.id == _p.me;
    if (!await _confirm(
      l.mobile_crew_people_device_revoke_confirm(title),
      mine
          ? l.mobile_crew_people_device_revoke_mine
          : l.mobile_crew_people_device_revoke_theirs(who.name),
      l.mobile_crew_people_device_revoke,
    )) {
      return;
    }
    await _run(
      d.nodeId,
      () => revokePersonDevice(ref, widget.device, d.nodeId),
      l.mobile_crew_people_device_revoked,
    );
  }

  Future<void> _leave() async {
    final l = context.l10n;
    final navigator = Navigator.of(context);
    if (!await _confirm(
      l.mobile_crew_people_leave_confirm(widget.serverName),
      l.mobile_crew_people_leave_hint(widget.serverName),
      l.mobile_crew_people_leave,
    )) {
      return;
    }
    final left = await _run(
      'leave',
      () => leaveCrewServer(ref, widget.device),
      l.mobile_crew_people_left(widget.serverName),
    );
    // Every device of theirs is cut off, this phone's too: nothing here can be read again.
    if (left) navigator.maybePop();
  }

  Future<void> _copyLink(InviteRecord i) async {
    final l = context.l10n;
    await _run(i.id, () async {
      final link = await renewInviteLink(ref, widget.device, i.id);
      await Clipboard.setData(ClipboardData(text: link));
    }, l.mobile_crew_people_invite_copied);
  }

  Future<void> _revokeInvite(InviteRecord i) async {
    final l = context.l10n;
    if (!await _confirm(
      l.mobile_crew_people_invite_revoke_confirm,
      l.mobile_crew_people_invite_revoke_hint,
      l.mobile_crew_people_invite_revoke,
    )) {
      return;
    }
    await _run(
      i.id,
      () => revokeInvite(ref, widget.device, i.id),
      l.mobile_crew_people_invite_revoked,
    );
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final owner = _p.isOwner;
    final info = ref.watch(hostInfoProvider(widget.device)).value;
    final canInvite = owner && (info?.hasInvites ?? false);
    final invites = owner
        ? ref.watch(crewInvitesProvider(widget.device))
        : const AsyncData<List<InviteRecord>>([]);
    final alone = owner && _p.members.length == 1;
    final body = Theme.of(context).textTheme.bodyMedium!
        .copyWith(color: c.muted, height: 1.4);
    return ListView(
      // The tab bar floats over this screen: the last card scrolls clear of it.
      padding: const EdgeInsets.fromLTRB(
        Space.lg,
        Space.lg,
        Space.lg,
        Space.lg + kFloatingBarScrollPad,
      ),
      children: [
        Text(
          owner
              ? l.mobile_crew_people_owner_hint
              : l.mobile_crew_people_member_hint(widget.serverName),
          style: body,
        ),
        SectionHeader(l.mobile_crew_people_members),
        for (final person in _p.ordered)
          _PersonCard(
            person: person,
            people: _p,
            busy: _busy,
            onRevoke: (d) => _revokeDevice(person, d),
            onLeave: _leave,
          ),
        AtlasCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                l.mobile_crew_people_invite_label,
                style: Theme.of(context).textTheme.bodyLarge!
                    .copyWith(fontWeight: FontWeight.w600),
              ),
              const SizedBox(height: Space.xs),
              Text(
                alone
                    ? l.mobile_crew_people_empty_hint(widget.serverName)
                    : owner
                    ? l.mobile_crew_people_invite_hint(widget.serverName)
                    : l.mobile_crew_people_owner_only(widget.serverName),
                style: body,
              ),
              const SizedBox(height: Space.sm),
              Align(
                alignment: Alignment.centerLeft,
                child: FilledButton(
                  key: const Key('people-invite'),
                  onPressed: canInvite
                      ? () => widget.openInvite(context, device: widget.device)
                      : null,
                  child: Text(l.mobile_crew_people_invite_action),
                ),
              ),
            ],
          ),
        ),
        if (owner) ...[
          Text(l.mobile_crew_people_computer_only, style: body),
          ...switch (invites) {
            AsyncData(:final value) when value.isNotEmpty => [
              SectionHeader(l.mobile_crew_people_pending),
              Text(l.mobile_crew_people_pending_hint, style: body),
              const SizedBox(height: Space.sm),
              for (final i in value)
                _InviteCard(
                  invite: i,
                  people: _p,
                  busy: _busy.contains(i.id),
                  onCopy: () => _copyLink(i),
                  onRevoke: () => _revokeInvite(i),
                ),
            ],
            AsyncError(:final error) => [
              SectionHeader(l.mobile_crew_people_pending),
              Text(
                l.mobile_crew_people_pending_error(
                  error is StateError ? error.message : '$error',
                ),
                style: body.copyWith(color: c.error),
              ),
            ],
            _ => const <Widget>[],
          },
        ],
        if (_p.roles.isNotEmpty) ...[
          SectionHeader(l.mobile_crew_people_roles_title),
          for (final r in _p.roles)
            AtlasCard(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    roleLabel(l, r.role),
                    style: Theme.of(context).textTheme.bodyLarge!
                        .copyWith(fontWeight: FontWeight.w600),
                  ),
                  const SizedBox(height: Space.xs),
                  Text(
                    l.mobile_crew_people_roles_can(abilitySentence(l, r.can)),
                    style: body,
                  ),
                  Text(
                    r.cannot.isEmpty
                        ? l.mobile_crew_people_roles_nothing
                        : l.mobile_crew_people_roles_cannot(
                            abilitySentence(l, r.cannot),
                          ),
                    style: body,
                  ),
                ],
              ),
            ),
        ],
      ],
    );
  }
}

String _when(BuildContext context, int secs) =>
    DateFormat.MMMd(Localizations.localeOf(context).toString())
        .add_Hm()
        .format(DateTime.fromMillisecondsSinceEpoch(secs * 1000));

class _PersonCard extends StatelessWidget {
  const _PersonCard({
    required this.person,
    required this.people,
    required this.busy,
    required this.onRevoke,
    required this.onLeave,
  });
  final Person person;
  final CrewPeople people;
  final Set<String> busy;
  final void Function(PersonDevice) onRevoke;
  final VoidCallback onLeave;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final text = Theme.of(context).textTheme;
    final me = person.id == people.me;
    final name = person.unnamedOwner
        ? l.mobile_crew_people_owner_name
        : person.name;
    final invitedBy = person.invitedBy == null
        ? null
        : person.invitedBy == people.me
        ? l.mobile_crew_people_you
        : people.nameOf(person.invitedBy!) ?? l.mobile_crew_people_someone_gone;
    final facts = [
      person.githubLogin != null
          ? l.mobile_crew_people_github(person.githubLogin!)
          : l.mobile_crew_people_no_github,
      if (person.createdAt > 0)
        l.mobile_crew_people_joined(
          DateFormat.yMMMd(Localizations.localeOf(context).toString()).format(
            DateTime.fromMillisecondsSinceEpoch(person.createdAt * 1000),
          ),
        ),
      if (invitedBy != null) l.mobile_crew_people_invited_by(invitedBy),
      person.lastActive != null
          ? l.mobile_crew_people_active(_when(context, person.lastActive!))
          : l.mobile_crew_people_never_active,
    ];
    final devices = person.devices;
    // At the larger text sizes the chips go under the name: beside it they leave the name a column of two letters.
    final large = _largeText(context);
    final nameText = Text(
      name,
      style: text.bodyLarge!.copyWith(fontWeight: FontWeight.w600),
    );
    final chips = <Widget>[
      if (me) AtlasChip(l.mobile_crew_people_you, tone: c.accent),
      AtlasChip(
        roleLabel(l, person.role),
        tone: person.role == CrewRole.owner ? c.accent : c.muted,
      ),
    ];
    return AtlasCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            crossAxisAlignment: large
                ? CrossAxisAlignment.start
                : CrossAxisAlignment.center,
            children: [
              ExcludeSemantics(
                child: CircleAvatar(
                  radius: 16,
                  backgroundColor: HSLColor.fromAHSL(
                    1,
                    (name.hashCode % 360).toDouble(),
                    .45,
                    .38,
                  ).toColor(),
                  child: Text(
                    _initials(name),
                    style: text.bodySmall!.copyWith(color: Colors.white),
                  ),
                ),
              ),
              const SizedBox(width: Space.md),
              Expanded(
                child: large
                    ? Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          nameText,
                          const SizedBox(height: Space.xs),
                          Wrap(
                            spacing: Space.xs,
                            runSpacing: Space.xs,
                            children: chips,
                          ),
                        ],
                      )
                    : nameText,
              ),
              if (!large) ...[
                for (var i = 0; i < chips.length; i++) ...[
                  if (i > 0) const SizedBox(width: Space.xs),
                  chips[i],
                ],
              ],
            ],
          ),
          const SizedBox(height: Space.xs),
          Text(
            facts.join(' · '),
            style: text.bodyMedium!.copyWith(color: c.muted, height: 1.4),
          ),
          if (devices != null) ...[
            const SizedBox(height: Space.sm),
            if (devices.isEmpty)
              Text(
                l.mobile_crew_people_no_devices,
                style: text.bodySmall!.copyWith(color: c.muted),
              ),
            for (final d in devices)
              _DeviceLine(
                device: d,
                canRevoke: people.canRevoke(person),
                busy: busy.contains(d.nodeId),
                onRevoke: () => onRevoke(d),
              ),
          ],
          if (me && !person.isOwner)
            Align(
              alignment: Alignment.centerLeft,
              child: TextButton(
                key: const Key('people-leave'),
                onPressed: busy.contains('leave') ? null : onLeave,
                style: TextButton.styleFrom(foregroundColor: c.error),
                child: Text(l.mobile_crew_people_leave),
              ),
            ),
        ],
      ),
    );
  }
}

/// Text scaled past what a row of avatar, name and chips holds side by side (Dynamic Type's accessibility sizes).
bool _largeText(BuildContext context) =>
    MediaQuery.textScalerOf(context).scale(16) / 16 > 1.3;

String _initials(String name) {
  final words = name.trim().split(RegExp(r'\s+')).where((w) => w.isNotEmpty);
  final letters = [
    for (final w in words.take(2)) String.fromCharCode(w.runes.first),
  ];
  return letters.join().toUpperCase();
}

class _DeviceLine extends StatelessWidget {
  const _DeviceLine({
    required this.device,
    required this.canRevoke,
    required this.busy,
    required this.onRevoke,
  });
  final PersonDevice device;
  final bool canRevoke;
  final bool busy;
  final VoidCallback onRevoke;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final text = Theme.of(context).textTheme;
    final title = device.name.isEmpty
        ? device.nodeId.substring(0, 8)
        : device.name;
    final seen = device.connected
        ? l.mobile_crew_people_device_connected
        : device.lastSeen != null
        ? l.mobile_crew_people_device_seen(_when(context, device.lastSeen!))
        : l.mobile_crew_people_device_never;
    final revoke = canRevoke
        ? Semantics(
            label: l.mobile_crew_people_device_revoke_named(title),
            button: true,
            excludeSemantics: true,
            child: TextButton(
              key: Key('people-revoke-${device.nodeId}'),
              onPressed: busy ? null : onRevoke,
              style: TextButton.styleFrom(foregroundColor: c.error),
              child: Text(l.mobile_crew_people_device_revoke),
            ),
          )
        : null;
    // At the larger text sizes the button goes under the device: beside it the device is left a few letters a line.
    final large = _largeText(context);
    return Padding(
      padding: const EdgeInsets.only(top: Space.xs),
      child: Row(
        crossAxisAlignment: large
            ? CrossAxisAlignment.start
            : CrossAxisAlignment.center,
        children: [
          Padding(
            padding: EdgeInsets.only(top: large ? Space.xs : 0),
            child: Icon(
              device.desktop ? Icons.laptop_mac : Icons.smartphone,
              size: 18,
              color: c.muted,
            ),
          ),
          const SizedBox(width: Space.sm),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(title, style: text.bodyMedium),
                Text(
                  '${device.desktop ? l.mobile_crew_people_device_desktop : l.mobile_crew_people_device_phone} · $seen',
                  style: text.bodySmall!.copyWith(color: c.muted),
                ),
                if (large && revoke != null) revoke,
              ],
            ),
          ),
          if (!large && revoke != null) revoke,
        ],
      ),
    );
  }
}

class _InviteCard extends StatelessWidget {
  const _InviteCard({
    required this.invite,
    required this.people,
    required this.busy,
    required this.onCopy,
    required this.onRevoke,
  });
  final InviteRecord invite;
  final CrewPeople people;
  final bool busy;
  final VoidCallback onCopy;
  final VoidCallback onRevoke;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final text = Theme.of(context).textTheme;
    final role = roleLabel(l, invite.role);
    final by = invite.createdBy == people.me
        ? l.mobile_crew_people_you
        : people.nameOf(invite.createdBy) ?? l.mobile_crew_people_someone_gone;
    final facts = [
      role,
      l.mobile_crew_people_invite_expires(_when(context, invite.expiresAt)),
      l.mobile_crew_people_invite_by(by),
    ].join(' · ');
    return AtlasCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            invite.name != null
                ? l.mobile_crew_people_invite_for(invite.name!)
                : l.mobile_crew_people_invite_as(role),
            style: text.bodyLarge!.copyWith(fontWeight: FontWeight.w600),
          ),
          Text(facts, style: text.bodyMedium!.copyWith(color: c.muted)),
          const SizedBox(height: Space.sm),
          Wrap(
            spacing: Space.sm,
            children: [
              if (invite.locked)
                AtlasChip(l.mobile_crew_people_invite_locked, tone: c.error)
              else
                OutlinedButton(
                  key: Key('people-copy-${invite.id}'),
                  onPressed: busy ? null : onCopy,
                  child: Text(l.mobile_crew_people_invite_copy),
                ),
              TextButton(
                key: Key('people-revoke-invite-${invite.id}'),
                onPressed: busy ? null : onRevoke,
                style: TextButton.styleFrom(foregroundColor: c.error),
                child: Text(l.mobile_crew_people_invite_revoke),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
