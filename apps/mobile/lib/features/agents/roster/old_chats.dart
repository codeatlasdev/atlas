/// The conversations of a computer that are not on the list: what `chat_sessions` finds for the words searched for,
/// of every engine, the ones a terminal had included.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/ui/agent_logo.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/ui/route_page.dart';
import 'package:atlas_mobile/features/agents/roster/roster.dart';
import 'package:atlas_mobile/features/agents/roster/agent_row_tile.dart';
import 'package:atlas_mobile/features/chat/chat_screen.dart';

/// One of `chat_sessions`' rows.
typedef OldChat = Map<String, dynamic>;

/// [sessions] is null where the computer cannot search them.
typedef OldChats = ({List<OldChat>? sessions});

final oldChatsProvider = FutureProvider.autoDispose
    .family<OldChats, (MacDevice, String)>(retry: (_, _) => null, (
      ref,
      key,
    ) async {
      final (device, query) = key;
      // A pause in the typing, so a word is one search and not one per letter.
      var live = true;
      ref.onDispose(() => live = false);
      await Future<void>.delayed(const Duration(milliseconds: 250));
      if (!live) return (sessions: const <OldChat>[]);
      final mux = await requireMux(ref, device);
      final reply = await mux.call('chat_sessions', {
        'query': query,
        'limit': 30,
      });
      if (reply['ok'] != true) {
        // An Atlas that has never heard of it.
        if ('${reply['error']}'.contains('unknown variant')) {
          return (sessions: null);
        }
        throw HostRefusal.fromReply(reply, computer: true);
      }
      return (
        sessions: [
          for (final s
              in (reply['data'] as Map)['sessions'] as List? ?? const [])
            (s as Map).cast<String, dynamic>(),
        ],
      );
    });

/// The section under the rows while words are searched for: what the computers found, or why one could not look.
({List<Widget> found, List<Widget> notes}) oldChatResults(
  BuildContext context,
  WidgetRef ref, {
  required List<MacDevice> devices,
  required List<AgentRow> rows,
  required String query,
}) {
  if (query.isEmpty) return (found: const [], notes: const []);
  final l = context.l10n;
  final c = AtlasColors.of(context);
  final small = Theme.of(context).textTheme.bodySmall!.copyWith(color: c.muted);
  Widget line(String text) => Padding(
    padding: const EdgeInsets.fromLTRB(Space.lg, Space.sm, Space.lg, 0),
    child: Text(text, style: small),
  );
  final found = <(MacDevice, OldChat)>[];
  final notes = <Widget>[];
  for (final d in devices) {
    final listed = {
      for (final r in rows)
        if (r.device == d) ?r.conversation,
    };
    ref
        .watch(oldChatsProvider((d, query)))
        .when(
          loading: () {},
          error: (_, _) => notes.add(line(l.mobile_chat_old_failed(d.name))),
          data: (got) {
            final sessions = got.sessions;
            if (sessions == null) {
              final version =
                  ref.watch(hostInfoProvider(d)).value?.version ?? '?';
              notes.add(line(l.mobile_chat_old_unsupported(d.name, version)));
              return;
            }
            for (final s in sessions) {
              // One the list already shows is not shown twice, and one with no id cannot be gone on with.
              if (listed.contains(s['conversation']) ||
                  s['conversation'] == null && s['session_id'] == null) {
                continue;
              }
              found.add((d, s));
            }
          },
        );
  }
  return (
    found: [
      if (found.isNotEmpty)
        Padding(
          padding: const EdgeInsets.fromLTRB(Space.lg, Space.lg, Space.lg, 0),
          child: Text(
            l.mobile_chat_old_title,
            style: Theme.of(context).textTheme.titleSmall,
          ),
        ),
      for (final (d, s) in found)
        ListTile(
          leading: AgentLogo('${s['agent']}', size: 28),
          title: Text(
            '${s['title'] ?? s['prompt'] ?? agentLabel(l, '${s['agent']}')}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
          subtitle: Text(
            [
              '${s['cwd'] ?? ''}'.split('/').last,
              shortAge(l, (s['updated_ms'] as num?)?.toInt() ?? 0),
              if (devices.length > 1) d.name,
            ].where((t) => t.isNotEmpty).join(' · '),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
          onTap: () => _goOn(context, ref, d, s, rows),
        ),
    ],
    notes: notes,
  );
}

/// What is open is shown where it is, never started a second time; anything else goes on in a chat.
Future<void> _goOn(
  BuildContext context,
  WidgetRef ref,
  MacDevice device,
  OldChat s,
  List<AgentRow> rows,
) async {
  final l = context.l10n;
  var conversation = s['conversation'] as String?;
  final pane = (s['open'] as Map?)?['pane'];
  final shown = rows.where((r) => r.device == device && r.pane == pane);
  if (shown.isNotEmpty) return openRow(context, shown.first);
  if (s['outside'] == true) {
    final go = await showDialog<bool>(
      context: context,
      builder: (dialog) => AlertDialog(
        title: Text(l.mobile_chat_outside_title),
        content: Text(l.mobile_chat_outside_message),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(dialog),
            child: Text(l.common_action_cancel),
          ),
          TextButton(
            onPressed: () => Navigator.pop(dialog, true),
            child: Text(l.mobile_chat_outside_go),
          ),
        ],
      ),
    );
    if (go != true || !context.mounted) return;
  }
  Object? failure;
  if (conversation == null) {
    try {
      final mux = await requireMuxOf(ref, device);
      final reply = await mux.call('chat_open', {
        'agent': s['agent'],
        'session_id': s['session_id'],
      });
      if (reply['ok'] == true) {
        conversation = (reply['data'] as Map)['conversation'] as String;
      } else {
        failure = HostRefusal.fromReply(reply, computer: true);
      }
    } on DeviceUnavailable catch (e) {
      failure = e.message;
    }
  }
  if (!context.mounted) return;
  if (conversation == null) {
    ScaffoldMessenger.of(context)
        .showSnackBar(problemSnackBar(failure!, computer: device.name));
    return;
  }
  await pushScreen<void>(
    context,
    ChatScreen.chat(
      device: device,
      conversation: conversation,
      title: s['title'] as String?,
    ),
    root: true,
  );
}
