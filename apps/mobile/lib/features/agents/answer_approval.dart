/// Answering a project agent's permission prompt, from its chat and from its row on the Agents tab.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/agent_approval.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/features/crew/command_id.dart';

/// Sends `agent_approve`; a failure is said in a snackbar and the prompt stays up, since the agent is
/// still waiting for this answer.
Future<void> answerAgentApproval(
  BuildContext context,
  WidgetRef ref,
  MacDevice device,
  AgentApproval a,
  bool allow,
) async {
  final Multiplexer mux;
  try {
    mux = await requireMuxOf(ref, device);
  } on DeviceUnavailable catch (e) {
    if (context.mounted) {
      ScaffoldMessenger.of(context)
          .showSnackBar(SnackBar(content: Text(e.message)));
    }
    return;
  }
  final resp = await withCommandId(
    'approve:${a.paneKey}:${a.req}',
    (commandId) => mux.call('agent_approve', {
      'pane': a.paneKey,
      'req': a.req,
      'allow': allow,
      // An Allow of a call whose input the event left out names the digest of the input that was shown first.
      if (allow && a.inputOmitted != null)
        'input_sha256': a.inputOmitted!.sha256,
      'command_id': commandId,
    }),
  );
  if (resp['ok'] != true && context.mounted) {
    ScaffoldMessenger.of(context).showSnackBar(
      problemSnackBar(
        HostRefusal.fromReply(resp, computer: true),
        computer: device.name,
      ),
    );
  }
}
