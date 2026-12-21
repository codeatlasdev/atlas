/// What the app says about each permission, in one place so every explanation, every "off" state and the
/// Settings rows use the same words. The iOS/Android usage strings (Info.plist, the manifest) say the same
/// thing in the system's own prompt.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/permissions/permissions.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';

class PermissionCopy {
  const PermissionCopy({
    required this.icon,
    required this.title,
    required this.why,
    required this.private,
    required this.offTitle,
    required this.offWhat,
    required this.offHint,
    required this.restrictedHint,
    required this.unavailableTitle,
    required this.unavailableHint,
  });

  final IconData icon;

  /// The explanation's headline.
  final String title;

  /// One sentence: what it is for.
  final String why;

  /// What stays private.
  final String private;

  /// The state when the system will not ask again: its headline, what stops working, and the way forward.
  final String offTitle;
  final String offWhat;
  final String offHint;

  /// Shown instead of [offHint] when a device policy forbids it: Settings cannot change that.
  final String restrictedHint;

  /// This phone cannot do it at all (no camera, no lock set up): its headline and the way around it.
  final String unavailableTitle;
  final String unavailableHint;
}

/// The words of [p]. The permissions added with the catalog (the microphone, speech recognition) read [l10n]
/// (English without it); the older ones are still English in code, like the screens that show them.
PermissionCopy permissionCopy(AtlasPermission p, [AppLocalizations? l10n]) {
  final l = l10n ?? lookupAppLocalizations(const Locale('en'));
  return switch (p) {
    AtlasPermission.camera => PermissionCopy(
      icon: Icons.photo_camera_outlined,
      title: l.mobile_permissions_permission_copy_allow_camera,
      why: l.mobile_permissions_permission_copy_atlas_reads_qr_code,
      private:
          l.mobile_permissions_permission_copy_nothing_recorded_photo_leaves,
      offTitle: l.mobile_permissions_permission_copy_camera_access_off,
      offWhat: l.mobile_permissions_permission_copy_atlas_cannot_scan_pairing,
      offHint: l.mobile_permissions_permission_copy_turn_camera_atlas_settings,
      restrictedHint:
          l.mobile_permissions_permission_copy_setting_phone_like_screen,
      unavailableTitle:
          l.mobile_permissions_permission_copy_no_camera_available,
      unavailableHint:
          l.mobile_permissions_permission_copy_paste_link_printed_under,
    ),
    AtlasPermission.notifications => PermissionCopy(
      icon: Icons.notifications_active_outlined,
      title: l.mobile_permissions_permission_copy_get_notified_when_away,
      why: l.mobile_permissions_permission_copy_approvals_finished_agents,
      private: l.mobile_permissions_permission_copy_notification_says_only_what,
      offTitle: l.mobile_permissions_permission_copy_notifications_off,
      offWhat:
          l.mobile_permissions_permission_copy_approvals_finished_agents_will,
      offHint: l.mobile_permissions_permission_copy_turn_notifications_atlas,
      restrictedHint:
          l.mobile_permissions_permission_copy_setting_phone_stops_apps,
      unavailableTitle:
          l.mobile_permissions_permission_copy_notifications_not_available,
      unavailableHint: l.mobile_permissions_permission_copy_build_atlas_has_no,
    ),
    AtlasPermission.faceId => PermissionCopy(
      icon: Icons.face_unlock_outlined,
      title: l.mobile_permissions_permission_copy_confirm,
      why: l.mobile_permissions_permission_copy_before_typing_into_computer,
      private: l.mobile_permissions_permission_copy_face_id_stays_phone,
      offTitle: l.mobile_permissions_permission_copy_phone_has_no_lock,
      offWhat: l.mobile_permissions_permission_copy_atlas_cannot_confirm_so,
      offHint: l.mobile_permissions_permission_copy_set_passcode_phone_s,
      restrictedHint:
          l.mobile_permissions_permission_copy_setting_phone_stops_apps_2,
      unavailableTitle: l.mobile_permissions_permission_copy_phone_has_no_lock,
      unavailableHint:
          l.mobile_permissions_permission_copy_set_passcode_phone_s,
    ),
    AtlasPermission.localNetwork => PermissionCopy(
      icon: Icons.wifi_rounded,
      title: l.mobile_permissions_permission_copy_find_computer_wi_fi,
      why: l.mobile_permissions_permission_copy_same_network_atlas_connects,
      private: l.mobile_permissions_permission_copy_only_own_computer_contacted,
      offTitle: l.mobile_permissions_permission_copy_direct_connection_off,
      offWhat:
          l.mobile_permissions_permission_copy_atlas_reaches_computer_through,
      offHint: l.mobile_permissions_permission_copy_turn_local_network_atlas,
      restrictedHint:
          l.mobile_permissions_permission_copy_setting_phone_stops_apps_3,
      unavailableTitle:
          l.mobile_permissions_permission_copy_direct_connection_not,
      unavailableHint:
          l.mobile_permissions_permission_copy_atlas_reaches_computer_through_2,
    ),
    AtlasPermission.microphone => PermissionCopy(
      icon: Icons.mic_none_rounded,
      title: l.mobile_voice_perm_mic_title,
      why: l.mobile_voice_perm_mic_why,
      private: l.mobile_voice_perm_mic_private,
      offTitle: l.mobile_voice_perm_mic_off_title,
      offWhat: l.mobile_voice_perm_mic_off_what,
      offHint: l.mobile_voice_perm_mic_off_hint,
      restrictedHint: l.mobile_voice_perm_mic_restricted,
      unavailableTitle: l.mobile_voice_perm_mic_unavailable_title,
      unavailableHint: l.mobile_voice_perm_mic_unavailable_hint,
    ),
    AtlasPermission.speech => PermissionCopy(
      icon: Icons.graphic_eq_rounded,
      title: l.mobile_voice_perm_speech_title,
      why: l.mobile_voice_perm_speech_why,
      private: l.mobile_voice_perm_speech_private,
      offTitle: l.mobile_voice_perm_speech_off_title,
      offWhat: l.mobile_voice_perm_speech_off_what,
      offHint: l.mobile_voice_perm_speech_off_hint,
      restrictedHint: l.mobile_voice_perm_speech_restricted,
      unavailableTitle: l.mobile_voice_perm_speech_unavailable_title,
      unavailableHint: l.mobile_voice_perm_speech_unavailable_hint,
    ),
  };
}
