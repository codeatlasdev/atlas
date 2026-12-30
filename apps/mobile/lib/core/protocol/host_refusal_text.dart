/// What a person reads when hostd refuses a request: the refusal's stable `code` and `args` (`REPLY_CODES` in hostd's
/// `protocol.rs`) said in the app's language, with what is missing and who can grant it. The phone's twin of the desktop's
/// `hostMessages.ts` for the refusals a read can meet: a device without a scope, a member whose role is too low.
///
/// A refusal with a code this build has no sentence for gets a generic one, never the code or hostd's English text. A failure
/// with no code at all is a plain text (a full queue, a missing file) and keeps it.
library;

import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/people/role_text.dart';

const deviceForbidden = 'device.forbidden';
const memberForbidden = 'crew.member.forbidden';
const memberUnknown = 'crew.member.unknown';

/// Whether [e] is a refusal for lack of permission: a scope of the paired device or a role of its member. Older hostds say it
/// only as `forbidden` or `forbidden: <scope>`.
bool isPermissionRefusal(HostRefusal e) => switch (e.code) {
  deviceForbidden || memberForbidden || memberUnknown => true,
  null => e.text == 'forbidden' || e.text.startsWith('forbidden: '),
  _ => false,
};

/// [scope] (`read`, `act`, `approve`, `term_read`, `term_write`) as a phrase after "does not include"; null for one this build
/// does not know.
String? scopePhrase(AppLocalizations l, String scope) => switch (scope) {
  'read' => l.mobile_problem_scope_read,
  'act' => l.mobile_problem_scope_act,
  'approve' => l.mobile_problem_scope_approve,
  'term_read' => l.mobile_problem_scope_term_read,
  'term_write' => l.mobile_problem_scope_term_write,
  _ => null,
};

/// The sentence for [error]; [where] is the name of the computer that refused.
String hostRefusalText(
  AppLocalizations l,
  HostRefusal error, {
  required String where,
}) {
  switch (error.code) {
    case deviceForbidden:
      final scope = scopePhrase(l, '${error.args['scope']}');
      return scope == null
          ? l.mobile_problem_scope_missing_any(where)
          : l.mobile_problem_scope_missing(where, scope);
    case memberForbidden:
      if (error.args['reach'] == 'projects') {
        return l.mobile_problem_member_projects;
      }
      final ability = abilityPhrase(l, '${error.args['ability']}');
      final role = roleWord(l, '${error.args['role']}');
      final needs = roleWord(l, '${error.args['needs']}');
      return ability == null
          ? l.mobile_problem_refused_unknown(where)
          : l.mobile_problem_member_forbidden(role, ability, needs);
    case memberUnknown:
      return l.mobile_problem_member_unknown;
    case 'agent.session_missing':
      return l.mobile_agents_error_session_missing;
    case 'agent.session_unreadable':
      return l.mobile_agents_error_session_unreadable;
    case 'agent.busy':
      return l.mobile_agents_error_busy;
    case null:
      // An older hostd: the code is the text.
      if (error.text == 'forbidden') {
        return l.mobile_problem_scope_missing_any(where);
      }
      if (error.text.startsWith('forbidden: ')) {
        final scope = scopePhrase(
          l,
          error.text.substring('forbidden: '.length),
        );
        return scope == null
            ? l.mobile_problem_scope_missing_any(where)
            : l.mobile_problem_scope_missing(where, scope);
      }
      return error.text;
    default:
      return l.mobile_problem_refused_unknown(where);
  }
}
