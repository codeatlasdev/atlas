/// The phone's quick send (#1259): a task that names no crewmate goes to the first mate of the crew server. With several
/// crewmates and none marked, the server queues nothing and says who it could ask: a button per crewmate, and after the
/// pick "Make Ana the first mate", the way the Telegram bot does it.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/explained.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/command_id.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';

/// `crew_send` found several crewmates and none is the first mate (args `choices`, `archived?`).
const firstMateAsk = 'crew.first_mate.ask';

/// `crew_send` found no crewmate to take the task.
const firstMateNobody = 'crew.first_mate.nobody';

/// Small badge next to the name of the first mate.
class FirstMateBadge extends StatelessWidget {
  const FirstMateBadge({super.key});

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: Space.sm, vertical: 2),
      decoration: BoxDecoration(
        color: c.accent.withValues(alpha: .14),
        borderRadius: BorderRadius.circular(999),
      ),
      child: Text(
        context.l10n.mobile_crew_first_mate_badge,
        style: Theme.of(context).textTheme.bodySmall!
            .copyWith(color: c.accent, fontWeight: FontWeight.w600),
      ),
    );
  }
}

/// Opens the new task sheet for the crew server [device].
Future<void> showFirstMateSheet(BuildContext context, MacDevice device) =>
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      showDragHandle: true,
      builder: (_) => FirstMateSheet(device: device),
    );

class FirstMateSheet extends ConsumerStatefulWidget {
  const FirstMateSheet({super.key, required this.device});
  final MacDevice device;

  @override
  ConsumerState<FirstMateSheet> createState() => _FirstMateSheetState();
}

typedef _Choice = ({String id, String name});

class _FirstMateSheetState extends ConsumerState<FirstMateSheet> {
  final _text = TextEditingController();
  bool _busy = false;
  Object? _error;

  /// Who the server offered to ask, while it waits for a pick; and the name of a first mate archived since.
  List<_Choice> _choices = const [];
  String? _archived;

  /// Who has the task, once it is queued, and whether the server can be told to make them the first mate.
  _Choice? _took;
  bool _offerMake = false;
  String? _made;

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  Future<void> _run(Future<void> Function() act) async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await act();
    } on DeviceUnavailable catch (e) {
      if (mounted) setState(() => _error = e.message);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Explained _failed(Map<String, dynamic> resp) => explained(
    context.l10n,
    HostRefusal.fromReply(resp),
    context.l10n.mobile_crew_first_mate_failed,
  );

  Future<void> _send() => _run(() async {
    final text = _text.text.trim();
    if (text.isEmpty) return;
    final mux = await requireMuxOf(ref, widget.device);
    final resp = await withCommandId(
      'first-mate:${widget.device.nodeId}:$text',
      (commandId) => mux.call('crew_send', {
        'prompt': text,
        'source': 'mobile',
        'command_id': commandId,
      }),
    );
    if (!mounted) return;
    if (resp['ok'] == true) return _queued(resp['data'] as Map, text);
    final refusal = HostRefusal.fromReply(resp);
    if (refusal.code == firstMateAsk) {
      setState(() {
        _choices = [
          for (final c in (refusal.args['choices'] as List? ?? const []))
            (id: (c as Map)['id'] as String, name: c['name'] as String),
        ];
        _archived = refusal.args['archived'] as String?;
      });
    } else if (refusal.code == firstMateNobody) {
      setState(() => _error = context.l10n.mobile_crew_first_mate_nobody);
    } else {
      setState(() => _error = _failed(resp));
    }
  });

  /// The pick: the same words to the crewmate chosen, through `crewmate_task`.
  Future<void> _sendTo(_Choice to) => _run(() async {
    final text = _text.text.trim();
    final mux = await requireMuxOf(ref, widget.device);
    final resp = await withCommandId(
      'first-mate:${widget.device.nodeId}:${to.id}:$text',
      (commandId) => mux.call('crewmate_task', {
        'id': to.id,
        'prompt': text,
        'source': 'mobile',
        'command_id': commandId,
      }),
    );
    if (!mounted) return;
    if (resp['ok'] != true) return setState(() => _error = _failed(resp));
    setState(() {
      _choices = const [];
      _offerMake = true;
    });
    _queued({
      'crewmate': {'id': to.id, 'name': to.name},
      'first_mate': false,
    }, text);
  });

  void _queued(Map data, String text) {
    final who = data['crewmate'] as Map;
    ref.invalidate(crewProvider(widget.device));
    setState(() {
      _took = (id: who['id'] as String, name: who['name'] as String);
      // A task of the first mate needs no offer; one of a pick, or of the only crewmate, does.
      _offerMake = _offerMake || data['first_mate'] != true;
    });
  }

  Future<void> _make(_Choice who) => _run(() async {
    final mux = await requireMuxOf(ref, widget.device);
    final resp = await mux.call('crewmate_set_first_mate', {'id': who.id});
    if (!mounted) return;
    if (resp['ok'] == true) {
      ref.invalidate(crewProvider(widget.device));
      return setState(() {
        _offerMake = false;
        _made = who.name;
      });
    }
    setState(
      () => _error = explained(
        context.l10n,
        HostRefusal.fromReply(resp),
        (why) => context.l10n.mobile_crew_first_mate_set_failed(who.name, why),
      ),
    );
  });

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final theme = Theme.of(context).textTheme;
    final took = _took;
    return SingleChildScrollView(
      padding: EdgeInsets.only(
        left: Space.xl,
        right: Space.xl,
        top: Space.sm,
        bottom: MediaQuery.of(context).viewInsets.bottom + Space.xl,
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(l.mobile_crew_first_mate_new_task, style: theme.titleLarge),
          const SizedBox(height: Space.lg),
          if (took == null) ...[
            TextField(
              controller: _text,
              enabled: !_busy && _choices.isEmpty,
              autofocus: true,
              minLines: 3,
              maxLines: 8,
              textCapitalization: TextCapitalization.sentences,
              decoration: InputDecoration(
                hintText: l.mobile_crew_first_mate_hint,
              ),
            ),
            const SizedBox(height: Space.lg),
            if (_choices.isNotEmpty) ...[
              Text(
                _archived == null
                    ? l.mobile_crew_first_mate_ask
                    : l.mobile_crew_first_mate_ask_archived(_archived!),
                style: theme.bodyLarge,
              ),
              const SizedBox(height: Space.sm),
              for (final choice in _choices)
                Padding(
                  padding: const EdgeInsets.only(bottom: Space.sm),
                  child: OutlinedButton(
                    onPressed: _busy ? null : () => _sendTo(choice),
                    child: Text(l.mobile_crew_first_mate_send_to(choice.name)),
                  ),
                ),
            ] else
              FilledButton(
                onPressed: _busy ? null : _send,
                child: Text(l.mobile_crew_first_mate_send),
              ),
          ] else ...[
            Text(
              l.mobile_crew_first_mate_has_it(took.name),
              style: theme.titleMedium,
            ),
            const SizedBox(height: Space.md),
            if (_made != null)
              Text(
                l.mobile_crew_first_mate_made(_made!),
                style: theme.bodyLarge!.copyWith(color: c.muted),
              )
            else if (_offerMake)
              OutlinedButton(
                onPressed: _busy ? null : () => _make(took),
                child: Text(l.mobile_crew_first_mate_make(took.name)),
              ),
          ],
          if (_error != null) ...[
            const SizedBox(height: Space.md),
            ProblemLine(
              _error!,
              style: theme.bodyMedium!.copyWith(color: c.error),
            ),
          ],
        ],
      ),
    );
  }
}
