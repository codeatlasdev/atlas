/// The crew-wide settings of one crew server: whether long replies are summarized, and by which model.
/// The desktop's Settings → Crew; saved with the `act` scope, so a read-only phone sees it but cannot change it.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/crew_people.dart' show CrewRole;
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/ui/async_view.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/accounts/engine_accounts_card.dart';
import 'package:atlas_mobile/features/crew/accounts/plan_usage_card.dart';
import 'package:atlas_mobile/features/crew/ops/agui_card.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/features/crew/ops/engine_signin.dart';
import 'package:atlas_mobile/features/crew/ops/notifications_section.dart';
import 'package:atlas_mobile/features/crew/people/crew_people_screen.dart';
import 'package:atlas_mobile/features/crew/people/people_provider.dart';
import 'package:atlas_mobile/core/ui/route_page.dart' show pushScreen;
import 'package:atlas_mobile/features/crew/permissions/mode_text.dart';
import 'package:atlas_mobile/features/crew/profile/profile_rows.dart';

class CrewSettingsScreen extends ConsumerWidget {
  const CrewSettingsScreen({super.key, required this.device});
  final MacDevice device;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final settings = ref.watch(crewSettingsProvider(device));
    return Scaffold(
      appBar: AppBar(
        title: Text(context.l10n.mobile_crew_list_crew_screen_crew_settings),
      ),
      body: AsyncView(
        value: settings,
        errorTitle: context.l10n.mobile_crew_settings_screen_couldn_t_read_crew,
        onRetry: () => ref.invalidate(crewSettingsProvider(device)),
        data: (s) => _Form(device: device, initial: s),
      ),
    );
  }
}

class _Form extends ConsumerStatefulWidget {
  const _Form({required this.device, required this.initial});
  final MacDevice device;
  final CrewSettings initial;

  @override
  ConsumerState<_Form> createState() => _FormState();
}

class _FormState extends ConsumerState<_Form> {
  /// What the server has, as far as this screen knows.
  late CrewSettings _saved = widget.initial;
  late bool _short = widget.initial.shortReplies;
  late PermissionMode _defaultMode = widget.initial.defaultMode;
  late bool _allowBypass = widget.initial.allowBypass;
  late int _planHold = widget.initial.planHoldPct ?? 0;
  late final _model = TextEditingController(
    text: widget.initial.shortRepliesModel ?? '',
  );
  bool _busy = false;
  String? _status;

  @override
  void dispose() {
    _model.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    setState(() {
      _busy = true;
      _status = null;
    });
    try {
      // An old server's one new switch is both of its own.
      final old = _saved.allowFullBypass;
      final next = CrewSettings(
        shortReplies: _short,
        shortRepliesModel: _model.text.trim(),
        defaultMode: _defaultMode,
        allowBypass: _allowBypass,
        allowFullBypass: old != null && _allowBypass != _saved.allowBypass
            ? _allowBypass
            : old,
        planHoldPct: _planHold == 0 ? null : _planHold,
        knowsPlanHold: widget.initial.knowsPlanHold,
      );
      await saveCrewSettings(ref, widget.device, next, was: _saved);
      _saved = next;
      if (mounted) {
        setState(
          () => _status = context.l10n.mobile_crew_settings_screen_saved,
        );
      }
    } catch (e) {
      if (mounted) {
        setState(
          () =>
              _status = context.l10n.mobile_crew_settings_screen_couldn_t_save(
                e is StateError ? e.message : e,
              ),
        );
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  /// Bypass off takes it out of the default too (hostd does the same), then saves.
  void _setAllowBypass(bool allow) {
    setState(() {
      _allowBypass = allow;
      if (!allow && _defaultMode == PermissionMode.bypass) {
        _defaultMode = PermissionMode.ask;
      }
    });
    _save();
  }

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final toolchain = ref.watch(crewToolchainProvider(widget.device)).value;
    // Only the owner changes these: for anyone else every control stays, off, and the page says who can use it (#1314).
    final role = ref.watch(crewRoleProvider(widget.device));
    final locked = role != null && role != CrewRole.owner;
    final off = _busy || locked;
    return ListView(
      padding: const EdgeInsets.all(Space.lg),
      children: [
        // The same sections, in the same order, as a crew server's settings page on the desktop.
        _SectionHeader(l.mobile_crew_people_title),
        AtlasCard(
          key: const Key('crew-settings-people'),
          onTap: () => pushScreen<void>(
            context,
            CrewPeopleScreen(
              device: widget.device,
              serverName: widget.device.name,
            ),
          ),
          child: Row(
            children: [
              Expanded(
                child: Text(
                  l.mobile_crew_people_settings_row,
                  style: Theme.of(context).textTheme.bodyMedium!
                      .copyWith(color: c.muted, height: 1.4),
                ),
              ),
              Icon(Icons.chevron_right_rounded, color: c.muted),
            ],
          ),
        ),
        if (locked)
          Padding(
            padding: const EdgeInsets.only(top: Space.sm),
            child: Text(
              l.mobile_crew_people_owner_only(widget.device.name),
              key: const Key('crew-settings-owner-only'),
              style: Theme.of(context).textTheme.bodyMedium!
                  .copyWith(color: c.muted, height: 1.4),
            ),
          ),
        _SectionHeader(l.mobile_crew_settings_permissions_title),
        AtlasCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                l.mobile_crew_settings_default_mode_title,
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(fontWeight: FontWeight.w600),
              ),
              const SizedBox(height: Space.xs),
              Text(
                l.mobile_crew_settings_default_mode_detail,
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(color: c.muted, height: 1.4),
              ),
              const SizedBox(height: Space.sm),
              SegmentedChoice(
                options: [
                  for (final m in PermissionMode.values)
                    if (m != PermissionMode.bypass || _allowBypass)
                      (m.wire, m.label(l)),
                ],
                value: _defaultMode.wire,
                onChanged: off
                    ? null
                    : (v) {
                        setState(
                          () => _defaultMode = PermissionMode.tryParse(v)!,
                        );
                        _save();
                      },
              ),
              const SizedBox(height: Space.xs),
              Text(
                _defaultMode.detail(l),
                style: Theme.of(context).textTheme.bodySmall!
                    .copyWith(color: c.muted, height: 1.35),
              ),
              const SizedBox(height: Space.sm),
              Row(
                children: [
                  Expanded(
                    child: Text(
                      l.mobile_crew_settings_allow_bypass_title,
                      style: Theme.of(context).textTheme.bodyMedium!
                          .copyWith(fontWeight: FontWeight.w600),
                    ),
                  ),
                  Semantics(
                    label: l.mobile_crew_settings_allow_bypass_title,
                    child: Switch(
                      key: const Key('crew-allow-bypass'),
                      value: _allowBypass,
                      onChanged: off ? null : _setAllowBypass,
                    ),
                  ),
                ],
              ),
              Text(
                l.mobile_crew_settings_allow_bypass_detail,
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(color: c.muted, height: 1.4),
              ),
              if (!_allowBypass) ...[
                const SizedBox(height: Space.sm),
                Text(
                  l.mobile_crew_settings_allow_bypass_unattended,
                  style: Theme.of(context).textTheme.bodyMedium!
                      .copyWith(color: c.muted, height: 1.4),
                ),
              ],
            ],
          ),
        ),
        _SectionHeader(l.mobile_crew_settings_section_agents),
        _EngineSignin(device: widget.device),
        EngineAccountsCards(device: widget.device),
        PlanUsageCard(device: widget.device),
        if (widget.initial.knowsPlanHold)
          AtlasCard(
            key: const Key('crew-plan-hold'),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  l.mobile_crew_accounts_plan_hold,
                  style: Theme.of(context).textTheme.bodyMedium!
                      .copyWith(fontWeight: FontWeight.w600),
                ),
                const SizedBox(height: Space.xs),
                Text(
                  l.mobile_crew_accounts_plan_hold_hint,
                  style: Theme.of(context).textTheme.bodyMedium!
                      .copyWith(color: c.muted, height: 1.4),
                ),
                const SizedBox(height: Space.sm),
                SegmentedChoice(
                  options: [
                    ('0', l.mobile_crew_accounts_plan_hold_off),
                    for (final p in {
                      70,
                      80,
                      90,
                      if (_planHold > 0) _planHold,
                    }.toList()..sort())
                      ('$p', l.mobile_crew_accounts_plan_hold_at(p)),
                  ],
                  value: '$_planHold',
                  onChanged: off
                      ? null
                      : (v) {
                          setState(() => _planHold = int.parse(v));
                          _save();
                        },
                ),
              ],
            ),
          ),
        AtlasCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      context.l10n.mobile_crew_settings_screen_short_replies,
                      style: Theme.of(context).textTheme.bodyLarge!
                          .copyWith(fontWeight: FontWeight.w600),
                    ),
                  ),
                  Semantics(
                    label:
                        context.l10n.mobile_crew_settings_screen_short_replies,
                    child: Switch(
                      key: const Key('crew-short-replies'),
                      value: _short,
                      onChanged: off
                          ? null
                          : (v) {
                              setState(() => _short = v);
                              _save();
                            },
                    ),
                  ),
                ],
              ),
              Text(
                context
                    .l10n
                    .mobile_crew_settings_screen_summarize_long_crewmate,
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(color: c.muted, height: 1.4),
              ),
            ],
          ),
        ),
        AtlasCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                context.l10n.mobile_crew_settings_screen_summary_model,
                style: Theme.of(context).textTheme.bodyLarge!
                    .copyWith(fontWeight: FontWeight.w600),
              ),
              const SizedBox(height: Space.sm),
              TextField(
                key: const Key('crew-model'),
                controller: _model,
                enabled: !locked,
                autocorrect: false,
                enableSuggestions: false,
                decoration: InputDecoration(
                  hintText: context
                      .l10n
                      .mobile_crew_settings_screen_empty_uses_server_default,
                ),
              ),
            ],
          ),
        ),
        // Only on a crew server that has AG-UI: no extra child of the list otherwise.
        if (ref.watch(aguiProvider(widget.device)).value != null) ...[
          _SectionHeader(l.mobile_crew_settings_section_integrations),
          AguiCard(device: widget.device),
        ],
        // Who is told, and when: the same section, between Integrations and Resources, as on the desktop.
        if (hasNotifications(ref, widget.device)) ...[
          _SectionHeader(l.mobile_crew_settings_section_notifications),
          NotificationsSection(device: widget.device),
        ],
        if (widget.initial.memoryBudget != null ||
            (toolchain?.isolated ?? false))
          _SectionHeader(l.mobile_crew_settings_section_resources),
        if (widget.initial.memoryBudget case final b?)
          AtlasCard(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Semantics(
                  header: true,
                  child: Text(
                    l.mobile_crew_settings_memory_title,
                    style: Theme.of(context).textTheme.bodyLarge!
                        .copyWith(fontWeight: FontWeight.w600),
                  ),
                ),
                const SizedBox(height: Space.xs),
                Text(
                  l.mobile_crew_settings_memory_detail,
                  style: Theme.of(context).textTheme.bodyMedium!
                      .copyWith(color: c.muted, height: 1.4),
                ),
                const SizedBox(height: Space.sm),
                Text(
                  key: const Key('crew-memory-budget'),
                  b.memTotal == null
                      ? l.mobile_crew_settings_memory_sum_only(
                          MemoryBudget.bytes(b.capsSum),
                        )
                      : l.mobile_crew_settings_memory_sum(
                          MemoryBudget.bytes(b.capsSum),
                          MemoryBudget.bytes(b.memTotal!),
                        ),
                  style: Theme.of(context).textTheme.bodyMedium!.copyWith(
                    fontWeight: FontWeight.w600,
                    color: b.over ? c.error : null,
                  ),
                ),
                if (b.over) ...[
                  const SizedBox(height: Space.xs),
                  Text(
                    l.mobile_crew_settings_memory_over,
                    style: Theme.of(context).textTheme.bodyMedium!
                        .copyWith(color: c.error, height: 1.4),
                  ),
                ],
              ],
            ),
          ),
        _ToolchainCard(device: widget.device),
        const SizedBox(height: Space.sm),
        Row(
          children: [
            Expanded(
              child: Text(
                _status ?? '',
                style: Theme.of(context).textTheme.bodyMedium!.copyWith(
                  color:
                      (_status ?? '').startsWith(
                        context.l10n.mobile_crew_settings_screen_saved,
                      )
                      ? c.success
                      : c.error,
                ),
              ),
            ),
            FilledButton(
              onPressed: off ? null : _save,
              child: Text(context.l10n.common_action_save),
            ),
          ],
        ),
      ],
    );
  }
}

/// A section of this screen, named and ordered like the sections of a crew server's settings page on the desktop.
class _SectionHeader extends StatelessWidget {
  const _SectionHeader(this.text);
  final String text;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      header: true,
      child: Padding(
        padding: const EdgeInsets.only(top: Space.md, bottom: Space.xs),
        child: Text(
          text,
          style: Theme.of(context).textTheme.titleMedium!
              .copyWith(fontWeight: FontWeight.w700),
        ),
      ),
    );
  }
}

/// The shared Rust toolchain of the crew server, read-only: what is installed and whether each project's pin is met. Hidden
/// on a server without per-crewmate users (no shared home) and on an older hostd.
class _ToolchainCard extends ConsumerWidget {
  const _ToolchainCard({required this.device});
  final MacDevice device;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final t = ref.watch(crewToolchainProvider(device)).value;
    if (t == null || !t.isolated) return const SizedBox.shrink();
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final body = Theme.of(context).textTheme.bodyMedium!;
    return AtlasCard(
      child: Column(
        key: const Key('crew-toolchain'),
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Semantics(
            header: true,
            child: Text(
              l.mobile_crew_settings_toolchain_title,
              style: Theme.of(context).textTheme.bodyLarge!
                  .copyWith(fontWeight: FontWeight.w600),
            ),
          ),
          const SizedBox(height: Space.xs),
          Text(
            l.mobile_crew_settings_toolchain_detail,
            style: body.copyWith(color: c.muted, height: 1.4),
          ),
          const SizedBox(height: Space.sm),
          if (t.toolchains.isEmpty)
            Text(l.mobile_crew_settings_toolchain_none, style: body)
          else
            Text(t.toolchains.join(', '), style: body),
          for (final p in t.projects) ...[
            const SizedBox(height: Space.xs),
            Text(
              p.met
                  ? l.mobile_crew_settings_toolchain_met(p.channel)
                  : p.missingChannel
                  ? l.mobile_crew_settings_toolchain_lacks_channel(p.channel)
                  : l.mobile_crew_settings_toolchain_lacks_parts(
                      p.channel,
                      p.missingParts.join(', '),
                    ),
              style: body.copyWith(
                fontWeight: FontWeight.w600,
                color: p.met ? c.success : c.error,
              ),
            ),
          ],
        ],
      ),
    );
  }
}

/// One row per engine the crew server can run: whether it is signed in, and Sign in (a terminal on the server that
/// runs only that engine's login command). Needs the `act` scope, like the other writes on this screen.
class _EngineSignin extends ConsumerWidget {
  const _EngineSignin({required this.device});
  final MacDevice device;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = AtlasColors.of(context);
    final engines = ref.watch(engineStatusProvider(device));
    return AtlasCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  context.l10n.mobile_crew_settings_screen_engine_sign,
                  style: Theme.of(context).textTheme.bodyLarge!
                      .copyWith(fontWeight: FontWeight.w600),
                ),
              ),
              IconButton(
                key: const Key('engines-refresh'),
                tooltip: context.l10n.mobile_crew_settings_screen_check_again,
                icon: const Icon(Icons.refresh_rounded, size: 20),
                onPressed: () => ref.invalidate(engineStatusProvider(device)),
              ),
            ],
          ),
          Text(
            context.l10n.mobile_crew_settings_screen_sign_each_crewmate_engine,
            style: Theme.of(context).textTheme.bodyMedium!
                .copyWith(color: c.muted, height: 1.4),
          ),
          const SizedBox(height: Space.sm),
          engines.when(
            loading: () => const Padding(
              padding: EdgeInsets.all(Space.md),
              child: Center(child: CircularProgressIndicator()),
            ),
            error: (e, _) => Text(
              context.l10n.mobile_crew_settings_screen_couldn_t_check_engines(
                e is StateError ? e.message : e,
              ),
              style: Theme.of(context).textTheme.bodyMedium!
                  .copyWith(color: c.error),
            ),
            data: (rows) => Column(
              children: [for (final s in rows) _row(context, ref, c, s)],
            ),
          ),
        ],
      ),
    );
  }

  Widget _row(
    BuildContext context,
    WidgetRef ref,
    AtlasColors c,
    EngineStatus s,
  ) {
    final color = switch (s.state) {
      'signed_in' => c.success,
      'needs_signin' => c.warning,
      _ => c.muted,
    };
    final info = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(s.label, style: Theme.of(context).textTheme.bodyLarge!),
        Text(
          s.textIn(context.l10n),
          style: Theme.of(context).textTheme.bodySmall!.copyWith(color: color),
        ),
      ],
    );
    // Not installed: nothing to sign in (install it from the desktop's Crew settings).
    final signIn = s.state == 'not_installed'
        ? null
        : OutlinedButton(
            key: Key('engine-signin-${s.engine}'),
            onPressed: () => openEngineSignin(context, ref, device, s.engine),
            child: Text(
              s.state == 'signed_in'
                  ? context.l10n.mobile_crew_settings_screen_sign_again
                  : context.l10n.mobile_crew_chat_engine_sign_in_here,
            ),
          );
    // At a large text size the button no longer fits beside the words: it goes under them.
    final stacked = MediaQuery.textScalerOf(context).scale(16) > 22;
    return Padding(
      key: Key('engine-${s.engine}'),
      padding: const EdgeInsets.symmetric(vertical: Space.xs),
      child: stacked
          ? Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                info,
                if (signIn != null) ...[
                  const SizedBox(height: Space.sm),
                  signIn,
                ],
              ],
            )
          : Row(
              children: [
                Expanded(child: info),
                ?signIn,
              ],
            ),
    );
  }
}
