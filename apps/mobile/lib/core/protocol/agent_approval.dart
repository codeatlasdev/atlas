/// A pending agent approval, from the `agent_approval` push event.
library;

import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';

/// Pending agent approval (from `agent_approval` push event).
class AgentApproval {
  final String paneKey;
  final String req;
  final String? toolName;
  final dynamic toolInput;

  /// hostd's word that the event left the input out because it was too large (`agent_approval_input` reads it).
  final ApprovalInputOmitted? inputOmitted;
  final String? agent;

  const AgentApproval({
    required this.paneKey,
    required this.req,
    this.toolName,
    this.toolInput,
    this.inputOmitted,
    this.agent,
  });

  factory AgentApproval.fromJson(Map<String, dynamic> j) => AgentApproval(
    paneKey: j['pane_key'] as String? ?? '',
    req: j['req'] as String? ?? '',
    toolName: j['tool_name'] as String?,
    toolInput: j['tool_input'],
    inputOmitted: ApprovalInputOmitted.tryParse(j['tool_input_omitted']),
    agent: j['agent'] as String?,
  );
}
