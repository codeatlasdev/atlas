/// Who answered a call first (`answered_by` of hostd's `agent_approval_done`, #1315): the name and when (unix seconds) the
/// phone's resolved card reads. Only a person's answer on a server with members carries it.
library;

import 'package:atlas_mobile/core/protocol/crew_author.dart';

class ApprovalAnswered {
  const ApprovalAnswered({
    required this.req,
    required this.name,
    required this.at,
    required this.allow,
    this.device,
  });

  final String req;
  final String name;

  /// Unix seconds.
  final int at;
  final bool allow;

  /// From where they answered, when hostd says (#1316).
  final AnswerDevice? device;

  /// The call's resolution from an `agent_approval_done` event, or `null` for a call nobody named answered (a timeout, a
  /// policy decision) and for any other event.
  static ApprovalAnswered? tryParse(Map<String, dynamic> ev) {
    final by = ev['answered_by'];
    final req = ev['req'];
    if (ev['ev'] != 'agent_approval_done' || req is! String || by is! Map) {
      return null;
    }
    final name = by['name'];
    final at = by['at'];
    if (name is! String || name.isEmpty || at is! int) return null;
    return ApprovalAnswered(
      req: req,
      name: name,
      at: at,
      allow: ev['decision'] == 'allow',
      device: AnswerDevice.tryParse(by['device']),
    );
  }
}
