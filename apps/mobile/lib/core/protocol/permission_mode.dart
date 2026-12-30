/// A crewmate's permission mode and how a tool approval is answered (`mode` of `crewmate_list`,
/// `crewmate_set_approval`, `crew_settings_*`; `scope` and `comment` of `agent_approve`). The wire contract is
/// hostd's (`crew/approval.rs`); `test/permission_modes_contract_test.dart` reads its real payloads.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:atlas_mobile/core/protocol/reply_error.dart';

/// What a crewmate may run without asking. Wire values are hostd's: `ask`, `edits`, `bypass`.
enum PermissionMode {
  /// Nothing runs without an answer.
  ask,

  /// File edits inside the crewmate's worktree run; everything else asks.
  edits,

  /// Never asks for permission. Drawn in the warning colour.
  bypass;

  String get wire => name;

  /// The mode of a wire value; null for one this app does not know (a newer hostd).
  static PermissionMode? tryParse(Object? wire) {
    // A hostd up to 1.5.0-alpha.33 lists its stronger mode as `full`.
    if (wire == 'full') return bypass;
    for (final m in values) {
      if (m.name == wire) return m;
    }
    return null;
  }

  /// The mode of a crewmate entry: `mode`, else what an older hostd's `approval` says (`auto` was Bypass).
  static PermissionMode ofEntry(Map<String, dynamic> j) =>
      tryParse(j['mode']) ?? (j['approval'] == 'auto' ? bypass : ask);
}

/// The mode to send. A hostd up to 1.5.0-alpha.33, known by the `allow_full_bypass` in its `crew_settings_get`, has a
/// second mode `full`: its own `bypass` still asks, so Bypass is `full` there while it allows it.
String wireMode(PermissionMode mode, bool? allowFullBypass) =>
    mode == PermissionMode.bypass && allowFullBypass == true
    ? 'full'
    : mode.wire;

/// How far an Allow reaches: this call, or the same kind of call for the rest of the task. There is no "always".
enum ApprovalScope {
  once,
  task;

  String get wire => name;
}

/// Why hostd forced a question that no mode removes (`pending_approval.rail`).
enum ApprovalRail {
  /// `.git/` internals, agent config, shell rc files, `.env*`, key files.
  protectedPath('protected_path'),

  /// A GitHub or webhook task that does not set `allow_auto`.
  noAuto('no_auto');

  const ApprovalRail(this.wire);
  final String wire;

  static ApprovalRail? tryParse(Object? wire) {
    for (final r in values) {
      if (r.wire == wire) return r;
    }
    return null;
  }
}

/// The longest comment hostd takes (`agent_approve`, trimmed); a longer one is cut here instead of refused there.
const approvalCommentMax = 2000;

/// The `agent_approve` arguments of an answer. `scope` goes only when it is not the default and never for a
/// call a rail holds (hostd ignores it there; saying so would suggest a grant that does not exist); `comment`
/// only when there is one after trimming.
Map<String, Object?> approvalAnswerArgs({
  required String pane,
  required String req,
  required bool allow,
  ApprovalScope scope = ApprovalScope.once,
  ApprovalRail? rail,
  String? comment,
  String? actionHash,
  String? inputSha256,
}) {
  var text = (comment ?? '').trim();
  if (text.length > approvalCommentMax) {
    text = text.substring(0, approvalCommentMax).trimRight();
  }
  return {
    'pane': pane,
    'req': req,
    'allow': allow,
    if (allow && scope == ApprovalScope.task && rail == null)
      'scope': scope.wire,
    if (text.isNotEmpty) 'comment': text,
    // The call as it was shown: hostd refuses the answer when the call that waits is another.
    if (actionHash != null && actionHash.isNotEmpty) 'action_hash': actionHash,
    // For a call whose event left its input out: the digest of the input the app showed before Allow (never on a deny).
    if (allow && inputSha256 != null && inputSha256.isNotEmpty)
      'input_sha256': inputSha256,
  };
}

/// A refusal hostd sent for a request: its stable `code` and `args` (`REPLY_CODES`), and the English `error`
/// text an older client shows. Null `code` is a plain text failure.
class HostRefusal implements Exception {
  const HostRefusal(this.text, {this.code, this.args = const {}});

  final String text;
  final String? code;
  final Map<String, dynamic> args;

  /// The refusal in a failed reply (`{ok: false, error, code?, args?}`).
  factory HostRefusal.fromReply(
    Map<String, dynamic> reply, {
    bool computer = false,
  }) => HostRefusal(
    replyError(reply, computer: computer),
    code: reply['code'] as String?,
    args: (reply['args'] as Map?)?.cast<String, dynamic>() ?? const {},
  );

  /// hostd's own text for a phone paired without the scope: `forbidden: approve`.
  bool get missingApproveScope => text == 'forbidden: approve';

  @override
  String toString() => text;
}

const approvalBypassDisabled = 'crew.approval.bypass_disabled';
const approvalUnsupportedEngine = 'crew.approval.unsupported_engine';
const approvalForbidden = 'crew.approval.forbidden';
const approvalStale = 'crew.approval.stale';

/// Another person answered this approval or card first (args `{member, name, at}`; `at` is unix seconds).
const cardAnswered = 'crew.card.answered';

/// A member answered a card that is a question to an end user of an app (args `{name, via}`): only that person answers it.
const cardEndUserOnly = 'crew.card.end_user_only';

/// An Allow of a call whose input the event left out, without the digest of the input the app showed.
const approvalInputUnseen = 'crew.approval.input_unseen';

/// `crewmate_task` on an archived crewmate (args `{id}`).
const crewmateArchived = 'crew.crewmate.archived';

/// Riverpod retries a provider that threw and shows it as loading meanwhile. hostd would refuse the same request
/// ten times over: a refusal is said at once. Everything else keeps the default.
Duration? noRetryOnRefusal(int count, Object error) =>
    error is HostRefusal ? null : ProviderContainer.defaultRetry(count, error);
