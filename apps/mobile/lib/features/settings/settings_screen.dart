import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

import 'package:atlas_mobile/features/agents/roster/roster_cache.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/explained.dart';
import 'package:atlas_mobile/core/app_info.dart';
import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/links.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/permissions/permission_ui.dart';
import 'package:atlas_mobile/core/permissions/permissions.dart';
import 'package:atlas_mobile/core/push/push_provider.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/grouped_list.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/motion_size.dart';
import 'package:atlas_mobile/features/home/home_screen.dart';

/// Settings tab, in groups: the paired computers (and pairing another), this phone, help, about.
class SettingsScreen extends ConsumerWidget {
  const SettingsScreen({super.key});

  Future<void> _forget(
    BuildContext context,
    WidgetRef ref,
    MacDevice device,
  ) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(
          context.l10n.mobile_settings_screen_forget(
            friendlyDeviceName(device.name),
          ),
        ),
        content: Text(
          context.l10n.mobile_settings_screen_phone_stops_connecting_pair,
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(context.l10n.common_action_cancel),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: AtlasColors.of(ctx).error,
            ),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(context.l10n.mobile_settings_screen_forget_2),
          ),
        ],
      ),
    );
    if (ok != true) return;
    await ref.read(macStorageProvider).removeDevice(device.nodeId);
    await ref.read(rosterCacheProvider).forget(device.nodeId);
    ref.invalidate(pairedDevicesProvider);
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final demo = ref.watch(demoModeProvider);
    final paired = ref.watch(pairedDevicesProvider);
    final devices = demo
        ? const [demoDevice]
        : paired.value ?? const <MacDevice>[];
    // Storage has not answered yet: one row's room is held (a person with a computer has at least one), so
    // the groups below do not jump down when the list arrives.
    final loading = !demo && paired.isLoading && !paired.hasValue;
    final version = ref.watch(appVersionProvider).value;
    return Scaffold(
      body: SafeArea(
        bottom: false,
        child: ListView(
          padding: EdgeInsets.only(
            bottom: Space.xxl + MediaQuery.paddingOf(context).bottom,
          ),
          children: [
            TabTitle(context.l10n.mobile_app_settings),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: Space.lg),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  RowGroup(
                    title: context.l10n.mobile_ui_floating_tab_bar_computers,
                    footer: context
                        .l10n
                        .mobile_settings_screen_phone_talks_each_computer,
                    children: [
                      if (loading) const _ComputerRowPlaceholder(),
                      for (final d in devices)
                        _ComputerRow(
                          device: d,
                          onForget: isDemo(d)
                              ? () =>
                                    ref.read(demoModeProvider.notifier).state =
                                        false
                              : () => _forget(context, ref, d),
                        ),
                      GroupRow(
                        icon: Icons.qr_code_scanner_rounded,
                        // While storage answers the room of one computer is held, so this already reads as the row
                        // after it: a title that changed (and could wrap differently) would move what is below.
                        title: devices.isEmpty && !loading
                            ? context
                                  .l10n
                                  .mobile_pairing_pair_screen_pair_computer
                            : context
                                  .l10n
                                  .mobile_settings_screen_pair_another_computer,
                        subtitle: context
                            .l10n
                            .mobile_settings_screen_atlas_desktop_settings_mobile,
                        onTap: () => context.push('/pair'),
                      ),
                      GroupRow(
                        icon: Icons.groups_outlined,
                        // i18n-ignore: product or engine name
                        title: 'Atlas Crew',
                        subtitle: context.l10n.mobile_chat_settings_crew,
                        onTap: () => context.push('/agents/crew'),
                      ),
                    ],
                  ),
                  // What the phone lets Atlas do, with the way to change it. Only the rows that exist on this phone
                  // (no push in a local build, no camera, Local Network is iOS only); the group opens its room
                  // downward when the answers arrive, so nothing above it moves and the groups below glide, never
                  // jump (Reduce motion: one step).
                  const _ThisPhone(),
                  RowGroup(
                    title: context.l10n.mobile_settings_screen_help,
                    children: [
                      GroupRow(
                        icon: Icons.menu_book_outlined,
                        title: context
                            .l10n
                            .mobile_settings_screen_atlas_mobile_guide,
                        subtitle: context
                            .l10n
                            .mobile_settings_screen_pairing_agents_approvals_crew,
                        kind: RowKind.external,
                        onTap: () => openLink(AtlasLinks.pairing),
                      ),
                      GroupRow(
                        icon: Icons.vpn_lock_outlined,
                        title: context
                            .l10n
                            .mobile_settings_screen_pairing_fails_vpn,
                        subtitle: context
                            .l10n
                            .mobile_settings_screen_warp_tailscale_other_tunnels,
                        kind: RowKind.external,
                        onTap: () => openLink(AtlasLinks.pairingBehindVpn),
                      ),
                      GroupRow(
                        icon: Icons.dns_outlined,
                        title: context
                            .l10n
                            .mobile_settings_screen_set_up_atlas_crew,
                        subtitle: context
                            .l10n
                            .mobile_settings_screen_agents_run_own_server,
                        kind: RowKind.external,
                        onTap: () => openLink(AtlasLinks.crewSetup),
                      ),
                    ],
                  ),
                  RowGroup(
                    title: context.l10n.mobile_settings_screen_about,
                    children: [
                      GroupRow(
                        icon: Icons.info_outline_rounded,
                        // i18n-ignore: product or engine name
                        title: 'Atlas Mobile',
                        subtitle: version ?? '…',
                        kind: RowKind.info,
                      ),
                      GroupRow(
                        icon: Icons.privacy_tip_outlined,
                        title:
                            context.l10n.mobile_settings_screen_privacy_policy,
                        subtitle: context
                            .l10n
                            .mobile_settings_screen_no_account_no_tracking,
                        kind: RowKind.external,
                        onTap: () => openLink(AtlasLinks.privacy),
                      ),
                      GroupRow(
                        icon: Icons.code_rounded,
                        title: context.l10n.mobile_settings_screen_source_code,
                        subtitle: context
                            .l10n
                            .mobile_settings_screen_open_source_mit_apache,
                        kind: RowKind.external,
                        onTap: () => openLink(AtlasLinks.source),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Settings → This phone: one row per permission this phone has, with its real state and the action that fits
/// it: "Turn on" / "Allow" asks (after the explanation), "Open Settings" is the way back from a refusal.
class _ThisPhone extends ConsumerWidget {
  const _ThisPhone();

  static const _all = [
    AtlasPermission.notifications,
    AtlasPermission.camera,
    AtlasPermission.localNetwork,
  ];

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final push = ref.watch(pushRegistrationProvider).value;
    final rows = <Widget>[
      for (final p in _all)
        if (ref.watch(permissionStateProvider(p)).value case final state?
            when state != PermissionState.unavailable)
          _PermissionRow(permission: p, state: state, push: push),
    ];
    return PermissionResumeRefresh(
      onResume: () {
        for (final p in _all) {
          ref.invalidate(permissionStateProvider(p));
        }
      },
      child: MotionSize(
        child: rows.isEmpty
            ? const SizedBox(width: double.infinity)
            : RowGroup(
                title: context.l10n.mobile_settings_screen_phone,
                children: rows,
              ),
      ),
    );
  }
}

class _PermissionRow extends ConsumerWidget {
  const _PermissionRow({
    required this.permission,
    required this.state,
    required this.push,
  });
  final AtlasPermission permission;
  final PermissionState state;

  /// The line about notifications reaching the computers (null when there is nothing to add).
  final Object? push;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final on = state == PermissionState.granted;
    final (icon, title) = switch (permission) {
      AtlasPermission.notifications => (
        on
            ? Icons.notifications_active_outlined
            : Icons.notifications_off_outlined,
        context.l10n.mobile_settings_screen_notifications,
      ),
      AtlasPermission.camera => (
        Icons.photo_camera_outlined,
        context.l10n.mobile_settings_screen_camera,
      ),
      _ => (
        Icons.wifi_rounded,
        context.l10n.mobile_settings_screen_local_network,
      ),
    };
    // Local Network cannot be read on iOS: "granted" only means the person was asked.
    final asked = permission == AtlasPermission.localNetwork && on;
    final subtitle = switch ((permission, state)) {
      (AtlasPermission.notifications, PermissionState.granted) =>
        push?.toString() ?? context.l10n.mobile_crew_profile_profile_rows_on,
      (AtlasPermission.camera, PermissionState.granted) =>
        context.l10n.mobile_crew_profile_profile_rows_on,
      (AtlasPermission.localNetwork, PermissionState.granted) =>
        context.l10n.mobile_settings_screen_direct_wi_fi_if,
      (AtlasPermission.notifications, PermissionState.notAsked) =>
        context.l10n.mobile_settings_screen_not_asked_yet_approvals,
      (AtlasPermission.camera, PermissionState.notAsked) =>
        context.l10n.mobile_settings_screen_not_asked_yet_used,
      (AtlasPermission.localNetwork, PermissionState.notAsked) =>
        context.l10n.mobile_settings_screen_not_asked_yet_atlas,
      (AtlasPermission.notifications, PermissionState.blocked) =>
        context.l10n.mobile_settings_screen_off_approvals_finished_agents,
      (AtlasPermission.camera, PermissionState.blocked) =>
        context.l10n.mobile_settings_screen_off_atlas_cannot_scan,
      (_, PermissionState.blocked) =>
        context.l10n.mobile_settings_screen_off_atlas_uses_relay,
      _ => context.l10n.mobile_permissions_permission_ui_restricted_phone,
    };
    final String? action = switch (state) {
      PermissionState.notAsked =>
        permission == AtlasPermission.notifications
            ? context.l10n.mobile_settings_screen_turn_on
            : context.l10n.mobile_crew_delegation_allow,
      PermissionState.blocked => context.l10n.mobile_app_open_settings,
      PermissionState.granted when asked =>
        context.l10n.mobile_app_open_settings,
      _ => null,
    };
    final button = action == null
        ? null
        : TextButton(
            onPressed: state == PermissionState.notAsked
                ? () => askPermission(context, ref, permission)
                : ref.read(permissionsProvider).openSettings,
            child: Text(action),
          );
    final why = push;
    final failed =
        permission == AtlasPermission.notifications &&
        on &&
        why is Explained &&
        why.details != null;
    return GroupRow(
      icon: icon,
      title: title,
      subtitle: failed ? null : subtitle,
      kind: RowKind.info,
      // Under the words, never beside them: the button is wide and would squeeze them into a column.
      below: failed ? ProblemLine(why) : button,
    );
  }
}

/// One paired computer: its name, whether it is reachable and the Atlas it runs; an update its channel offers
/// is a second row. Forgetting it is in the menu, not a red button on every row.
class _ComputerRow extends ConsumerWidget {
  const _ComputerRow({required this.device, required this.onForget});
  final MacDevice device;
  final VoidCallback onForget;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = AtlasColors.of(context);
    final demo = isDemo(device);
    final conn = ref.watch(connectionNotifierProvider(device));
    final online = conn.value != null;
    final info = online ? ref.watch(hostInfoProvider(device)).value : null;
    final (dot, status) = online
        ? (c.success, context.l10n.mobile_home_header_connected)
        : conn.isLoading
        ? (c.warning, context.l10n.mobile_home_header_connecting)
        : (c.faint, context.l10n.mobile_settings_screen_offline);
    final version = info == null
        ? null
        : context.l10n.mobile_settings_screen_atlas(info.version);
    return Column(
      children: [
        GroupRow(
          icon: Icons.laptop_mac_rounded,
          title: friendlyDeviceName(device.name),
          subtitle: [status, ?version].join(' · '),
          status: dot,
          kind: RowKind.info,
          trailing: PopupMenuButton<String>(
            tooltip: context.l10n.mobile_settings_screen_more,
            icon: Icon(Icons.more_horiz_rounded, color: c.muted),
            onSelected: (_) => onForget(),
            itemBuilder: (_) => [
              PopupMenuItem(
                value: 'forget',
                child: Text(
                  demo
                      ? context.l10n.mobile_settings_screen_leave_demo
                      : context.l10n.mobile_settings_screen_forget_computer,
                  style: TextStyle(color: c.error),
                ),
              ),
            ],
          ),
        ),
        if (info != null && info.updateAvailable) ...[
          Divider(
            height: 1,
            thickness: 1,
            indent: GroupRow.textInset,
            color: c.borderSubtle,
          ),
          GroupRow(
            icon: Icons.system_update_alt_rounded,
            title: context.l10n.mobile_settings_screen_atlas_available(
              info.offered!,
            ),
            subtitle: context.l10n.mobile_settings_screen_on(
              friendlyDeviceName(device.name),
            ),
            kind: RowKind.info,
          ),
        ],
      ],
    );
  }
}

/// The room of one computer row while storage answers: the same row, invisible, so nothing below moves when
/// the real one arrives.
class _ComputerRowPlaceholder extends StatelessWidget {
  const _ComputerRowPlaceholder();

  @override
  Widget build(BuildContext context) => const ExcludeSemantics(
    child: Opacity(
      opacity: 0,
      child: GroupRow(
        icon: Icons.laptop_mac_rounded,
        title: ' ',
        subtitle: ' ',
        kind: RowKind.info,
        trailing: SizedBox.square(dimension: kMinInteractiveDimension),
      ),
    ),
  );
}
