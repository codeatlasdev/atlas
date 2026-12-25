import 'package:atlas_mobile/core/ui/l10n.dart';

/// A service's state (the wire value, English) as a word in the phone's language. One the app does not know
/// is shown as sent.
String serviceStateWord(AppLocalizations l, String state) => switch (state) {
  'running' => l.mobile_agents_tree_status_running,
  'stopped' => l.mobile_agents_tree_status_stopped,
  'failed' => l.mobile_agents_tree_status_failed,
  'starting' => l.mobile_projects_state_starting,
  'unhealthy' => l.mobile_projects_state_unhealthy,
  'degraded' => l.mobile_projects_state_degraded,
  'disabled' => l.mobile_projects_state_disabled,
  'suspended' => l.mobile_projects_state_suspended,
  _ => state,
};
