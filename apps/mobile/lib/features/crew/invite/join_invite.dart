/// Joining a crew server from an invite link (#1313) on the phone: the sheet says which server, who invites, the role and
/// what it can and cannot do (from hostd's role table) before anything is paired; Join asks for a display name and,
/// optionally, a GitHub login. Every way an invite fails has its own words and a next step.
library;

import 'dart:math';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/device_label.dart';
import 'package:atlas_mobile/core/protocol/invite_link.dart';
import 'package:atlas_mobile/core/protocol/invite_models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/storage/mac_storage.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/people/role_text.dart';

enum JoinStep {
  loading,
  ready,
  joining,

  /// Expired, used, revoked or locked: [JoinState.problem] says which.
  ended,
  unreachable,
  newer,
  invalid,
  already,
  done,
  failed,
}

class JoinState {
  const JoinState({
    this.step = JoinStep.loading,
    this.preview,
    this.refusal,
    this.githubProblem,
  });
  final JoinStep step;
  final InvitePreview? preview;
  final InviteRefusal? refusal;

  /// Why the GitHub login was refused: it stays next to its field, nothing was spent.
  final InviteProblem? githubProblem;

  JoinState copy({
    JoinStep? step,
    InvitePreview? preview,
    InviteRefusal? refusal,
    InviteProblem? githubProblem,
    bool clearGithub = false,
  }) => JoinState(
    step: step ?? this.step,
    preview: preview ?? this.preview,
    refusal: refusal ?? this.refusal,
    githubProblem: clearGithub ? null : (githubProblem ?? this.githubProblem),
  );
}

final joinInviteProvider = NotifierProvider.autoDispose
    .family<JoinInviteNotifier, JoinState, InviteLink>(JoinInviteNotifier.new);

class JoinInviteNotifier extends Notifier<JoinState> {
  JoinInviteNotifier(this.link);
  final InviteLink link;

  @override
  JoinState build() {
    Future.microtask(load);
    return const JoinState();
  }

  /// One request on a connection of its own: a phone that is not paired may only ask this, and a failed join never
  /// leaves a half-open link behind.
  Future<Map<String, dynamic>> _ask(
    String cmd,
    Map<String, dynamic> args,
  ) async {
    final storage = ref.read(macStorageProvider);
    final connect = ref.read(transportFactoryProvider);
    final key = await _secretKey(storage);
    final Multiplexer mux;
    try {
      mux = Multiplexer(await connect(link.device(), key));
    } catch (e) {
      throw InviteRefusal(InviteProblem.unreachable, '$e');
    }
    try {
      return await mux.call(cmd, args);
    } on Exception catch (e) {
      throw InviteRefusal(InviteProblem.unreachable, '$e');
    } finally {
      await mux.close();
    }
  }

  Future<String> _secretKey(MacStorage storage) async {
    var key = await storage.loadSecretKey();
    if (key == null) {
      final rng = Random.secure();
      key = List<int>.generate(
        32,
        (_) => rng.nextInt(256),
      ).map((b) => b.toRadixString(16).padLeft(2, '0')).join();
      await storage.saveSecretKey(key);
    }
    return key;
  }

  void _fail(InviteRefusal r) {
    if (!ref.mounted) return;
    state = JoinState(
      step: switch (r.problem) {
        InviteProblem.unreachable => JoinStep.unreachable,
        InviteProblem.invalid => JoinStep.invalid,
        InviteProblem.expired ||
        InviteProblem.used ||
        InviteProblem.revoked ||
        InviteProblem.locked => JoinStep.ended,
        _ => JoinStep.failed,
      },
      preview: state.preview,
      refusal: r,
    );
  }

  Future<void> load() async {
    if (link.needsNewerApp) {
      state = const JoinState(step: JoinStep.newer);
      return;
    }
    state = JoinState(step: JoinStep.loading, preview: state.preview);
    try {
      final known = await ref.read(macStorageProvider).loadDevices();
      if (known.any((d) => d.nodeId == link.nodeId)) {
        if (ref.mounted) state = const JoinState(step: JoinStep.already);
        return;
      }
      final resp = await _ask('invite_preview', {'invite': link.token});
      if (resp['ok'] != true) throw InviteRefusal.fromReply(resp);
      final p = InvitePreview.fromJson(
        (resp['data'] as Map).cast<String, dynamic>(),
      );
      if (ref.mounted) state = JoinState(step: JoinStep.ready, preview: p);
    } on InviteRefusal catch (r) {
      _fail(r);
    }
  }

  Future<void> join({required String name, String github = ''}) async {
    final p = state.preview;
    if (p == null || state.step == JoinStep.joining) return;
    state = JoinState(step: JoinStep.joining, preview: p);
    // Read before the first await: leaving the screen disposes this, but a join the server accepted must still be saved.
    final storage = ref.read(macStorageProvider);
    try {
      final resp = await _ask('invite_redeem', {
        'invite': link.token,
        'name': name.trim(),
        if (github.trim().isNotEmpty) 'github': github.trim(),
        'device': await deviceLabel(),
      });
      if (resp['ok'] != true) throw InviteRefusal.fromReply(resp);
      await storage.upsertDevice(link.device(p.serverName));
      if (ref.mounted) {
        ref.invalidate(pairedDevicesProvider);
        state = JoinState(step: JoinStep.done, preview: p);
      }
    } on InviteRefusal catch (r) {
      if (r.problem == InviteProblem.githubUnknown ||
          r.problem == InviteProblem.githubUnreachable) {
        if (ref.mounted) {
          state = JoinState(
            step: JoinStep.ready,
            preview: p,
            refusal: r,
            githubProblem: r.problem,
          );
        }
        return;
      }
      _fail(r);
    }
  }
}

/// The route of a link: `/join?link=<the link>`, or the app's scheme arriving as `/join?node=…&invite=…`.
class JoinInviteScreen extends ConsumerStatefulWidget {
  const JoinInviteScreen({super.key, required this.link});
  final InviteLink link;

  @override
  ConsumerState<JoinInviteScreen> createState() => _JoinInviteScreenState();
}

class _JoinInviteScreenState extends ConsumerState<JoinInviteScreen> {
  late final _name = TextEditingController();
  final _github = TextEditingController();
  bool _prefilled = false;

  @override
  void dispose() {
    _name.dispose();
    _github.dispose();
    super.dispose();
  }

  void _close() {
    if (context.canPop()) {
      context.pop();
    } else {
      context.go('/agents');
    }
  }

  String _ask(
    AppLocalizations l,
    InviteRefusal? r,
    String? owner,
    String server,
  ) {
    final who = r?.owner ?? owner;
    if (who != null && who.isNotEmpty) {
      return l.mobile_crew_invite_join_ask_owner(who);
    }
    final named = r?.args['server'] as String? ?? server;
    return named.isEmpty
        ? l.mobile_crew_invite_join_ask_the_owner
        : l.mobile_crew_invite_join_ask_owner_of(named);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final s = ref.watch(joinInviteProvider(widget.link));
    final notifier = ref.read(joinInviteProvider(widget.link).notifier);
    final p = s.preview;
    if (p != null && !_prefilled) {
      _prefilled = true;
      _name.text = p.name ?? '';
    }
    final server = p?.serverName.isNotEmpty == true
        ? p!.serverName
        : widget.link.name;
    final title = switch (s.step) {
      JoinStep.done => l.mobile_crew_invite_join_done_title(server),
      JoinStep.already => l.mobile_crew_invite_join_already_title(server),
      JoinStep.unreachable => l.mobile_crew_invite_join_unreachable_title(
        server,
      ),
      JoinStep.newer => l.mobile_crew_invite_join_newer_title,
      JoinStep.invalid => l.mobile_crew_invite_join_invalid_title,
      JoinStep.failed => l.mobile_crew_invite_join_failed_title,
      JoinStep.ended => switch (s.refusal?.problem) {
        InviteProblem.expired => l.mobile_crew_invite_join_expired_title,
        InviteProblem.used => l.mobile_crew_invite_join_used_title,
        InviteProblem.revoked => l.mobile_crew_invite_join_revoked_title,
        _ => l.mobile_crew_invite_join_locked_title,
      },
      _ =>
        server.isEmpty
            ? l.mobile_crew_invite_join_title_unknown
            : l.mobile_crew_invite_join_title(server),
    };
    final role = p == null ? '' : roleWord(l, p.role);

    Widget body;
    List<Widget> actions;
    switch (s.step) {
      case JoinStep.loading:
        body = Semantics(
          liveRegion: true,
          label: l.mobile_crew_invite_join_loading,
          child: const Center(child: CircularProgressIndicator()),
        );
        actions = [_ghost(l.common_action_cancel, _close)];
      case JoinStep.ready || JoinStep.joining:
        final busy = s.step == JoinStep.joining;
        final can = abilityPhrases(l, p!.can);
        final cannot = cannotPhrases(l, p.cannot);
        body = ListView(
          children: [
            Text(
              p.who == null
                  ? l.mobile_crew_invite_join_invited_by_owner(server, role)
                  : l.mobile_crew_invite_join_invited_by(p.who!, role),
              style: TextStyle(color: c.muted),
            ),
            const SizedBox(height: Space.lg),
            if (p.crewmates.isNotEmpty) ...[
              Text(
                l.mobile_crew_invite_join_crew,
                style: Theme.of(context).textTheme.labelLarge,
              ),
              const SizedBox(height: Space.xs),
              Wrap(
                spacing: Space.sm,
                children: [
                  for (final m in p.crewmates) Chip(label: Text(m.name)),
                ],
              ),
              const SizedBox(height: Space.lg),
            ],
            _list(context, l.mobile_crew_invite_can_title, can),
            const SizedBox(height: Space.md),
            _list(context, l.mobile_crew_invite_cannot_title, cannot),
            if (p.note != null && p.note!.isNotEmpty) ...[
              const SizedBox(height: Space.lg),
              Text(p.note!, style: TextStyle(color: c.muted, height: 1.4)),
            ],
            const SizedBox(height: Space.lg),
            TextField(
              controller: _name,
              enabled: !busy,
              textCapitalization: TextCapitalization.words,
              onChanged: (_) => setState(() {}),
              decoration: InputDecoration(
                labelText: l.mobile_crew_invite_join_name_label,
                helperText: l.mobile_crew_invite_join_name_hint,
              ),
            ),
            const SizedBox(height: Space.md),
            TextField(
              controller: _github,
              enabled: !busy,
              autocorrect: false,
              decoration: InputDecoration(
                labelText: l.mobile_crew_invite_join_github_label,
                helperText: s.githubProblem == null
                    ? l.mobile_crew_invite_join_github_hint
                    : null,
                errorText: switch (s.githubProblem) {
                  InviteProblem.githubUnknown =>
                    l.mobile_crew_invite_join_github_unknown(
                      _github.text.trim(),
                    ),
                  InviteProblem.githubUnreachable =>
                    l.mobile_crew_invite_join_github_unreachable(
                      _github.text.trim(),
                    ),
                  _ => null,
                },
              ),
            ),
          ],
        );
        final blank = _name.text.trim().isEmpty;
        actions = [
          if (blank)
            Padding(
              padding: const EdgeInsets.only(bottom: Space.xs),
              child: Text(
                l.mobile_crew_invite_join_reason_name,
                style: TextStyle(color: c.muted),
              ),
            ),
          FilledButton(
            onPressed: busy || blank
                ? null
                : () => notifier.join(name: _name.text, github: _github.text),
            child: busy
                ? const SizedBox.square(
                    dimension: 18,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  )
                : Text(l.mobile_crew_invite_join_action),
          ),
          _ghost(l.common_action_cancel, busy ? null : _close),
        ];
      case JoinStep.done:
        body = ListView(
          children: [
            Text(l.mobile_crew_invite_join_done_role(role)),
            if (p!.note != null && p.note!.isNotEmpty) ...[
              const SizedBox(height: Space.md),
              Text(p.note!, style: TextStyle(color: c.muted, height: 1.4)),
            ],
            const SizedBox(height: Space.lg),
            for (final m in p.crewmates)
              Padding(
                padding: const EdgeInsets.only(bottom: Space.sm),
                child: Text(
                  l.mobile_crew_invite_join_hello(
                    m.name,
                    _firstSentence(m.role),
                  ),
                ),
              ),
          ],
        );
        actions = [
          FilledButton(
            onPressed: () => context.go('/agents/crew'),
            child: Text(l.mobile_crew_invite_join_open_crew),
          ),
        ];
      case JoinStep.already:
        body = Text(l.mobile_crew_invite_join_already_body);
        actions = [
          FilledButton(
            onPressed: () => context.go('/agents/crew'),
            child: Text(l.mobile_crew_invite_join_open_server),
          ),
          _ghost(l.common_action_close, _close),
        ];
      case JoinStep.ended:
        body = Text(_ask(l, s.refusal, p?.ownerName, server));
        actions = [_ghost(l.common_action_close, _close)];
      case JoinStep.unreachable:
        body = _withDetail(
          l.mobile_crew_invite_join_unreachable_body,
          s.refusal,
        );
        actions = [
          FilledButton(
            onPressed: notifier.load,
            child: Text(l.mobile_crew_invite_join_retry),
          ),
          _ghost(l.common_action_close, _close),
        ];
      case JoinStep.newer:
        body = Text(l.mobile_crew_invite_join_newer_body);
        actions = [_ghost(l.common_action_close, _close)];
      case JoinStep.invalid:
        body = _withDetail(l.mobile_crew_invite_join_invalid_body, s.refusal);
        actions = [_ghost(l.common_action_close, _close)];
      case JoinStep.failed:
        body = _withDetail(l.mobile_crew_invite_join_failed_body, s.refusal);
        actions = [
          FilledButton(
            onPressed: notifier.load,
            child: Text(l.mobile_crew_invite_join_retry),
          ),
          _ghost(l.common_action_close, _close),
        ];
    }

    return Scaffold(
      appBar: AppBar(title: Text(title)),
      body: SafeArea(
        child: Padding(
          padding: const EdgeInsets.all(Space.xl),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Expanded(child: body),
              ...actions,
            ],
          ),
        ),
      ),
    );
  }

  Widget _ghost(String label, VoidCallback? onPressed) =>
      TextButton(onPressed: onPressed, child: Text(label));

  Widget _list(BuildContext context, String title, List<String> items) {
    if (items.isEmpty) return const SizedBox.shrink();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(title, style: Theme.of(context).textTheme.labelLarge),
        for (final i in items) Text('• $i'),
      ],
    );
  }

  Widget _withDetail(String text, InviteRefusal? r) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Text(text),
      if (r != null && r.message.isNotEmpty) ...[
        const SizedBox(height: Space.sm),
        SelectableText(
          r.message,
          style: Theme.of(context).textTheme.bodySmall!
              .copyWith(color: AtlasColors.of(context).muted),
        ),
      ],
    ],
  );
}

/// The first sentence of what a crewmate does, for its hello.
String _firstSentence(String text, [int max = 120]) {
  final t = text.trim().replaceAll(RegExp(r'\s+'), ' ');
  final stop = t.indexOf(RegExp(r'[.!?](\s|$)'));
  final s = stop >= 0 ? t.substring(0, stop + 1) : t;
  return s.length > max ? '${s.substring(0, max - 1).trimRight()}…' : s;
}
