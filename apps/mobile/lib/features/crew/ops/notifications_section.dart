/// Notifications of a crew server on the phone (#1315), as the desktop's Notifications section: the escalation of
/// unanswered cards (read here, the owner changes it on the computer) and the member's own quiet hours.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_channels.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/core/ui/problem.dart';

/// Whether [device]'s crew server has the rows of this section.
bool hasNotifications(WidgetRef ref, MacDevice device) =>
    ref.watch(hostInfoProvider(device)).value?.hasChannels ?? false;

/// The two cards. A server that cannot read one of them (a role that may not read the policy, an old hostd) shows the
/// other alone.
class NotificationsSection extends ConsumerWidget {
  const NotificationsSection({super.key, required this.device});
  final MacDevice device;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final escalation = ref.watch(escalationProvider(device)).value;
    final prefs = ref.watch(memberPrefsProvider(device)).value;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Padding(
          padding: const EdgeInsets.only(bottom: Space.xs),
          child: Text(
            l.mobile_crew_settings_group_unanswered,
            style: Theme.of(context).textTheme.bodyMedium!
                .copyWith(fontWeight: FontWeight.w600, color: c.muted),
          ),
        ),
        _EscalationCard(escalation: escalation),
        if (prefs != null && !prefs.owner)
          _QuietHoursCard(device: device, prefs: prefs),
      ],
    );
  }
}

class _EscalationCard extends StatelessWidget {
  const _EscalationCard({required this.escalation});
  final Escalation? escalation;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final body = Theme.of(context).textTheme.bodyMedium!;
    final e = escalation;
    return AtlasCard(
      key: const Key('crew-escalation'),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  l.mobile_crew_settings_escalation_title,
                  style: Theme.of(context).textTheme.bodyLarge!
                      .copyWith(fontWeight: FontWeight.w600),
                ),
              ),
              // A phone does not write the crew's policy: the switch shows the state.
              Semantics(
                label: l.mobile_crew_settings_escalation_title,
                child: Switch(
                  key: const Key('crew-escalation-switch'),
                  value: e != null,
                  onChanged: null,
                ),
              ),
            ],
          ),
          Text(
            l.mobile_crew_settings_escalation_detail,
            style: body.copyWith(color: c.muted, height: 1.4),
          ),
          if (e != null) ...[
            const SizedBox(height: Space.sm),
            Row(
              children: [
                Expanded(
                  child: Text(l.mobile_crew_settings_escalation_minutes),
                ),
                Text(
                  '${e.afterMin}',
                  key: const Key('crew-escalation-minutes'),
                  style: body.copyWith(fontWeight: FontWeight.w600),
                ),
              ],
            ),
            if (e.orderKnown && e.order.isNotEmpty) ...[
              const SizedBox(height: Space.sm),
              Semantics(
                header: true,
                child: Text(
                  l.mobile_crew_settings_escalation_order,
                  style: body.copyWith(fontWeight: FontWeight.w600),
                ),
              ),
              for (final p in e.order)
                Padding(
                  padding: const EdgeInsets.only(top: Space.xs),
                  child: Row(
                    children: [
                      Expanded(child: Text(p.name)),
                      if (!p.reachable)
                        Text(
                          l.mobile_crew_settings_escalation_skipped,
                          style: Theme.of(context).textTheme.bodySmall!
                              .copyWith(color: c.muted),
                        ),
                    ],
                  ),
                ),
            ],
            const SizedBox(height: Space.xs),
            Text(
              l.mobile_crew_settings_escalation_owner_last,
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.muted),
            ),
          ],
          const SizedBox(height: Space.xs),
          Text(
            l.mobile_crew_settings_escalation_on_computer,
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
        ],
      ),
    );
  }
}

class _QuietHoursCard extends ConsumerStatefulWidget {
  const _QuietHoursCard({required this.device, required this.prefs});
  final MacDevice device;
  final MemberPrefs prefs;

  @override
  ConsumerState<_QuietHoursCard> createState() => _QuietHoursCardState();
}

class _QuietHoursCardState extends ConsumerState<_QuietHoursCard> {
  bool _busy = false;
  String? _error;

  Future<void> _save(QuietHours? quiet) async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await saveMemberPrefs(
        ref,
        widget.device,
        notify: widget.prefs.notifyWith(quiet),
      );
    } catch (e) {
      if (mounted) {
        setState(() => _error = problemLine(context.l10n, e));
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _pick(QuietHours q, {required bool from}) async {
    final text = from ? q.from : q.to;
    final parts = text.split(':');
    final picked = await showTimePicker(
      context: context,
      initialTime: TimeOfDay(
        hour: int.tryParse(parts.first) ?? 0,
        minute: int.tryParse(parts.last) ?? 0,
      ),
    );
    if (picked == null || !mounted) return;
    final hhmm =
        '${picked.hour.toString().padLeft(2, '0')}:${picked.minute.toString().padLeft(2, '0')}';
    await _save(from ? q.copyWith(from: hhmm) : q.copyWith(to: hhmm));
  }

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final quiet = widget.prefs.quiet;
    return AtlasCard(
      key: const Key('crew-quiet-hours'),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            l.mobile_crew_settings_quiet_title,
            style: Theme.of(context).textTheme.bodyLarge!
                .copyWith(fontWeight: FontWeight.w600),
          ),
          Row(
            children: [
              Expanded(child: Text(l.mobile_crew_settings_quiet_switch)),
              Semantics(
                label: l.mobile_crew_settings_quiet_switch,
                child: Switch(
                  key: const Key('crew-quiet-switch'),
                  value: quiet != null,
                  onChanged: _busy
                      ? null
                      // A phone does not know its IANA zone name: hours it turns on are on UTC's clock until the zone is set
                      // (hostd's rule when `tz` is left out), and the card says which clock it is.
                      : (on) => _save(on ? QuietHours.defaults : null),
                ),
              ),
            ],
          ),
          Text(
            l.mobile_crew_settings_quiet_detail,
            style: Theme.of(context).textTheme.bodyMedium!
                .copyWith(color: c.muted, height: 1.4),
          ),
          if (quiet != null) ...[
            const SizedBox(height: Space.sm),
            _TimeRow(
              rowKey: const Key('crew-quiet-from'),
              label: l.mobile_crew_settings_quiet_from,
              value: quiet.from,
              onTap: _busy ? null : () => _pick(quiet, from: true),
            ),
            _TimeRow(
              rowKey: const Key('crew-quiet-to'),
              label: l.mobile_crew_settings_quiet_to,
              value: quiet.to,
              onTap: _busy ? null : () => _pick(quiet, from: false),
            ),
            Text(
              key: const Key('crew-quiet-zone'),
              l.mobile_crew_settings_quiet_zone(quiet.tz ?? 'UTC'),
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.muted),
            ),
          ],
          if (_error != null) ...[
            const SizedBox(height: Space.xs),
            Text(
              _error!,
              style: Theme.of(context).textTheme.bodyMedium!
                  .copyWith(color: c.error),
            ),
          ],
        ],
      ),
    );
  }
}

class _TimeRow extends StatelessWidget {
  const _TimeRow({
    required this.rowKey,
    required this.label,
    required this.value,
    required this.onTap,
  });
  final Key rowKey;
  final String label;
  final String value;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      key: rowKey,
      onTap: onTap,
      child: ConstrainedBox(
        // A row you tap is at least the 48 dp a thumb needs.
        constraints: const BoxConstraints(minHeight: 48),
        child: Row(
          children: [
            Expanded(child: Text(label)),
            Text(
              value,
              style: Theme.of(context).textTheme.bodyLarge!.copyWith(
                fontWeight: FontWeight.w600,
                color: AtlasColors.of(context).accent,
              ),
            ),
          ],
        ),
      ),
    );
  }
}
