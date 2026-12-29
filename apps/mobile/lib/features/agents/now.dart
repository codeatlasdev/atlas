/// What one agent is doing this moment, in words: the single answer the chat's line and the Agents tab give.
library;

import 'package:atlas_mobile/core/protocol/agent_tree.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

/// What the words mean, for their colour.
enum NowTone { working, needsYou, done, failed, quiet }

class NowAct {
  const NowAct(this.text, this.tone, {this.sinceMs = 0});
  final String text;
  final NowTone tone;

  /// When it started (or, for something that ended, when it ended); 0 when unknown.
  final int sinceMs;

  /// The clock of something still going on runs; an ended one says how long ago.
  bool get running => tone == NowTone.working || tone == NowTone.needsYou;
}

/// The running tool call [node] started last.
int _callStarted(AgentNode? node) {
  for (final call in (node?.recent ?? const <RecentCall>[]).reversed) {
    if (call.status == 'running') return call.at;
  }
  return 0;
}

/// The main agent's: its pane's live [status], with its crew's [tree] for what it is at.
NowAct mainAct(AppLocalizations l, AgentStatus status, AgentTree tree) {
  final since = status.stateStartedAt;
  switch (status.state) {
    case 'blocked':
      return NowAct(
        l.mobile_inbox_attention_cards_waiting_approval,
        NowTone.needsYou,
        sinceMs: since,
      );
    case 'waiting':
      return NowAct(
        l.mobile_inbox_attention_cards_asked_something,
        NowTone.needsYou,
        sinceMs: since,
      );
    case 'working':
      final root = tree.node('');
      final now = root?.now;
      final call = _callStarted(root);
      if (now != null && now.isNotEmpty) {
        return NowAct(now, NowTone.working, sinceMs: call > 0 ? call : since);
      }
      return NowAct(
        tree.running > 0
            ? l.mobile_agents_tree_jobs_waiting(tree.running)
            : l.mobile_agents_tree_thinking,
        NowTone.working,
        sinceMs: since,
      );
    case 'done':
      return NowAct(
        l.mobile_agents_tree_now_strip_finished,
        NowTone.done,
        sinceMs: since,
      );
    default:
      return NowAct(l.mobile_agents_agent_info_idle, NowTone.quiet);
  }
}

/// A subagent's, from its node of the tree.
NowAct subAct(AppLocalizations l, AgentNode node, {int? nowMs}) {
  if (node.running) {
    final now = node.now;
    final call = _callStarted(node);
    return NowAct(
      now != null && now.isNotEmpty ? now : l.mobile_agents_tree_thinking,
      NowTone.working,
      sinceMs: call > 0
          ? call
          : node.durationMs > 0
          ? (nowMs ?? DateTime.now().millisecondsSinceEpoch) - node.durationMs
          : 0,
    );
  }
  final (text, tone) = switch (node.status) {
    'completed' => (l.mobile_agents_tree_now_strip_finished, NowTone.done),
    'failed' => (l.mobile_crew_run_tool_failed, NowTone.failed),
    'aborted' => (l.mobile_agents_tree_now_strip_stopped, NowTone.failed),
    'pending' => (l.mobile_agents_tree_now_strip_waiting_start, NowTone.quiet),
    _ => (l.mobile_agents_agent_info_idle, NowTone.quiet),
  };
  return NowAct(text, tone, sinceMs: node.updatedAt);
}
