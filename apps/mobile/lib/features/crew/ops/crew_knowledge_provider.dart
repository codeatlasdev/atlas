/// The reads and writes behind the organization memory screen (#699): the records of a crew server and the owner's
/// decisions. hostd is the only writer; every decision is a command, and the list is read again after it.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_knowledge.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/reply_error.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';

/// Thrown when the crew server has no organization memory (an older hostd): the screen says so instead of an error.
class KnowledgeUnsupported implements Exception {
  const KnowledgeUnsupported();
}

/// The records of [device]'s crew server (`knowledge_list`), what needs a decision first.
final knowledgeProvider = FutureProvider.autoDispose
    .family<KnowledgeList, MacDevice>((ref, device) async {
      final info = await ref.watch(hostInfoProvider(device).future);
      if (!info.caps.contains(knowledgeCap)) throw const KnowledgeUnsupported();
      final data = await callCrew(ref, device, 'knowledge_list', {
        'limit': 500,
      });
      final list = KnowledgeList.parse(data);
      if (list == null) {
        throw StateError(phoneL10n().mobile_app_crew_sent_no_records);
      }
      return list;
    });

/// One owner command on [device] (`Act` scope); throws with the server's reason when it refuses. The list is read
/// again after it.
Future<void> _command(
  WidgetRef ref,
  MacDevice device,
  String cmd,
  Map<String, dynamic> args,
) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call(cmd, args);
  if (resp['ok'] != true) {
    throw StateError(replyError(resp));
  }
  ref.invalidate(knowledgeProvider(device));
}

/// `approve`, `retract`, `restore` or `delete` of record [id].
Future<void> decideKnowledge(
  WidgetRef ref,
  MacDevice device,
  String id,
  String action,
) => _command(ref, device, 'knowledge_decide', {'id': id, 'action': action});

/// Rewrite the text of record [id]: the owner becomes its author and no stranger's text stands behind it any more.
Future<void> rewriteKnowledge(
  WidgetRef ref,
  MacDevice device,
  String id,
  String text,
) => _command(ref, device, 'knowledge_update', {'id': id, 'text': text});
