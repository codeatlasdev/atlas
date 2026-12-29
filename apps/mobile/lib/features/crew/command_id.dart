import 'dart:math';

/// One `command_id` per user action (#682). hostd answers a repeat of a mutating crew command (`crewmate_task`,
/// `crewmate_answer`, `crewmate_action_answer`, `agent_approve`, `crewmate_cancel`, and a phone's `agent_send`) with the first result instead
/// of acting again. So a retry of an action whose reply was lost must carry the SAME id, and a new action a new
/// one. [key] names the action (what it does, to what, and for a task its words); never put a secret in it.
///
/// The id of an attempt that did not succeed is kept for the next attempt of that key and dropped when one
/// succeeds, so the same words sent later are a new task. A refusal keeps it too: hostd leaves no receipt for a
/// command that failed, so the retry with the same id is simply another attempt.
final _pending = <String, String>{};

/// How many unfinished actions keep their id; the oldest are forgotten.
const _keep = 32;

final _random = Random.secure();

String _fresh() {
  final bytes = List<int>.generate(16, (_) => _random.nextInt(256));
  return bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();
}

/// Runs [send] (a [Multiplexer.call] with `command_id` in its args) with the id of the action [key]. The reply
/// decides whether the action is over: `ok` retires the id, anything else (a refusal, a dropped line, a missed
/// deadline) keeps it for the retry.
Future<Map<String, dynamic>> withCommandId(
  String key,
  Future<Map<String, dynamic>> Function(String commandId) send,
) async {
  final id = _pending.putIfAbsent(key, _fresh);
  if (_pending.length > _keep) _pending.remove(_pending.keys.first);
  final out = await send(id);
  if (out['ok'] == true) _pending.remove(key);
  return out;
}
