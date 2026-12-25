/// What a permission mode looks like and says: its icon, colour, name and one line, and the words for what hostd
/// refuses. Ask and Accept edits are neutral; Bypass, the only mode that runs what you did not look at, is the one
/// drawn in the warning colour and Full bypass, which waits for nobody, in the error colour.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/explained.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

extension PermissionModeLook on PermissionMode {
  /// Lock, pencil, shield: the same glyphs as Atlas Desktop.
  IconData get icon => switch (this) {
    PermissionMode.ask => Icons.lock_outline_rounded,
    PermissionMode.edits => Icons.edit_outlined,
    PermissionMode.bypass => Icons.shield_outlined,
    PermissionMode.full => Icons.gpp_maybe_outlined,
  };

  /// Amber for Bypass and red for Full bypass; the other two read as plain secondary text.
  Color color(AtlasColors c) => switch (this) {
    PermissionMode.bypass => c.warning,
    PermissionMode.full => c.error,
    _ => c.muted,
  };

  String label(AppLocalizations l) => switch (this) {
    PermissionMode.ask => l.mobile_crew_mode_ask,
    PermissionMode.edits => l.mobile_crew_mode_edits,
    PermissionMode.bypass => l.mobile_crew_mode_bypass,
    PermissionMode.full => l.mobile_crew_mode_full,
  };

  String detail(AppLocalizations l) => switch (this) {
    PermissionMode.ask => l.mobile_crew_mode_ask_detail,
    PermissionMode.edits => l.mobile_crew_mode_edits_detail,
    PermissionMode.bypass => l.mobile_crew_mode_bypass_detail,
    PermissionMode.full => l.mobile_crew_mode_full_detail,
  };
}

/// The words for a failure of `crewmate_set_approval` or `crewmate_create`: hostd's coded refusals in the app's
/// language, a phone paired without the `approve` scope, an unreachable computer, else the server's own text.
Object modeFailure(AppLocalizations l, Object error) {
  if (error is! HostRefusal) return error;
  if (error.missingApproveScope) return l.mobile_crew_mode_error_no_access;
  return switch (error.code) {
    approvalBypassDisabled => l.mobile_crew_mode_error_bypass_disabled,
    approvalFullDisabled => l.mobile_crew_mode_error_full_disabled,
    approvalForbidden => l.mobile_crew_mode_error_forbidden,
    approvalUnsupportedEngine => l.mobile_crew_mode_error_unsupported_engine(
      engineLabels['${error.args['engine']}'] ??
          '${error.args['engine'] ?? ''}',
    ),
    _ => explained(l, error, l.mobile_crew_mode_error_generic),
  };
}

/// The words for a failure of `agent_approve`.
Object approvalFailure(AppLocalizations l, Object error) {
  if (error is! HostRefusal) return error;
  if (error.missingApproveScope) return l.mobile_crew_mode_error_no_access;
  if (error.code == approvalStale) return l.mobile_crew_approval_stale;
  final answered = _answeredBy(l, error);
  if (answered != null) return answered;
  if (error.code == approvalInputUnseen) {
    return l.mobile_crew_approval_input_unseen;
  }
  return error;
}

/// "Already answered by Luan · 14:02" for the refusal of a second answer (`crew.card.answered`), else `null`.
Object? _answeredBy(AppLocalizations l, HostRefusal error) {
  if (error.code != cardAnswered) return null;
  // Said without the name or the time: the server's words go under "Details".
  final bare = Explained(l.mobile_problem_no_words, error.text);
  final name = error.args['name'];
  final at = error.args['at'];
  if (name is! String || at is! int) return bare;
  return l.mobile_crew_approval_answered_by(name, answeredClock(at));
}

/// The clock time (HH:MM) of a unix-seconds moment, as "Answered by Luan · 14:02" says it.
String answeredClock(int unixSeconds) {
  final t = DateTime.fromMillisecondsSinceEpoch(unixSeconds * 1000);
  String two(int n) => n.toString().padLeft(2, '0');
  return '${two(t.hour)}:${two(t.minute)}';
}

/// "This card is a question to Eduardo (via Koatla): only they can answer it" for `crew.card.end_user_only`, else `null`.
String? _endUserOnly(AppLocalizations l, HostRefusal error) {
  if (error.code != cardEndUserOnly) return null;
  final name = error.args['name'];
  if (name is! String) return null;
  final via = error.args['via'];
  return l.mobile_crew_people_end_user_only(
    via is String ? l.mobile_crew_people_author_via(name, via) : name,
  );
}

/// The words for a failure of `crewmate_action_answer`: who was first when somebody was, that it is an end user's to answer when
/// it is, else the server's own text.
Object cardFailure(AppLocalizations l, Object error) {
  if (error is HostRefusal) {
    return _answeredBy(l, error) ?? _endUserOnly(l, error) ?? error;
  }
  return error;
}
