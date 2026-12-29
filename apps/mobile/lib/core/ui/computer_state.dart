/// How a screen says "this computer is not here": reaching it, can't reach it, or it needs an update.
/// The sentences live here once; the home, the pairing flow, a chat and every `AsyncView` use them.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_logo.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/problem.dart';

/// What the "reaching" state says under its title.
String reachingMessage(AppLocalizations l) =>
    l.mobile_ui_computer_state_directly_when_possible_through;

/// What "can't reach" says under its title.
String unreachableMessage(AppLocalizations l) =>
    l.mobile_ui_computer_state_check_awake_atlas_installed;

/// The full-screen state of a computer that is not connected. [device] null is the pairing flow, where
/// there is no computer yet ("your computer").
///
/// - [connecting]: reaching it (animated logo, no action).
/// - otherwise: its protocol mismatch when it answered but speaks another protocol (the fix), else
///   "Can't reach" with "Try again" (which asks the connection to try now).
class ReachingView extends ConsumerWidget {
  const ReachingView({super.key, this.device, required this.connecting});
  final MacDevice? device;
  final bool connecting;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final d = device;
    final name = d?.name ?? context.l10n.mobile_ui_computer_state_computer;
    // The computer answered but speaks another protocol: one state with its fix, not "can't reach".
    final mismatch = connecting || d == null
        ? null
        : ref.watch(protocolMismatchProvider(d));
    if (connecting) {
      return EmptyState(
        icon: AtlasLogo(size: d == null ? 96 : 80, animated: true),
        title: context.l10n.mobile_ui_computer_state_reaching(name),
        message: reachingMessage(context.l10n),
      );
    }
    // Not reachable, or reachable but on another protocol: what happened and how to fix it.
    return ProblemView(
      problem: d == null
          ? Problem.of(
              context.l10n,
              DeviceOffline(
                MacDevice(
                  nodeId: '',
                  name: context.l10n.mobile_ui_computer_state_computer,
                ),
              ),
              doing: context.l10n.mobile_ui_computer_state_reach,
            )
          : Problem.of(
              context.l10n,
              mismatch == null
                  ? DeviceOffline(d)
                  : DeviceProtocolMismatch(d, mismatch),
              doing: context.l10n.mobile_ui_computer_state_reach,
              computer: d.name,
            ),
      onRetry: d == null || mismatch != null
          ? null
          : () => ref.invalidate(connectionNotifierProvider(d)),
    );
  }
}

/// The one line over a screen that keeps showing what it has (a chat's history) while its computer is
/// off or has stopped answering ([linkStalledProvider]). Nothing while the computer is connected, or while a protocol mismatch is what the screen says
/// (the `ProtocolBanner` above covers that).
class OfflineStrip extends ConsumerWidget {
  const OfflineStrip({super.key, required this.device, this.suffix = ''});
  final MacDevice device;

  /// What the screen still shows, appended: ` · history shown`.
  final String suffix;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final online = ref.watch(connectionNotifierProvider(device)).value != null;
    final stalled = ref.watch(linkStalledProvider(device));
    if ((online && !stalled) ||
        ref.watch(protocolMismatchProvider(device)) != null) {
      return const SizedBox.shrink();
    }
    final c = AtlasColors.of(context);
    return Container(
      width: double.infinity,
      color: c.warning.withValues(alpha: .12),
      padding: const EdgeInsets.symmetric(
        horizontal: Space.lg,
        vertical: Space.sm,
      ),
      child: Row(
        children: [
          Icon(Icons.wifi_off_rounded, size: 14, color: c.warning),
          const SizedBox(width: Space.sm),
          Flexible(
            child: Text(
              // A link still held is being replaced: not "offline" yet.
              '${online ? context.l10n.mobile_agents_tab_reconnecting(device.name) : DeviceOffline(device).message}$suffix',
              overflow: TextOverflow.ellipsis,
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.warning),
            ),
          ),
        ],
      ),
    );
  }
}
