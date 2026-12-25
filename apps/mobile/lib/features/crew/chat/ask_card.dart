/// The card for a question the agent is blocked on (`ask_user`): the question, one button per option and
/// "Other…" for a typed answer (always, whatever `allow_text` says). The answer goes out as `crewmate_answer` (Act scope); the
/// card closes by itself when the task's push brings the answered ask.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/ask_request.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/features/crew/chat/crewmate_card_frame.dart';
import 'package:atlas_mobile/features/crew/command_id.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/widgets/other_choice.dart';

class TaskAskCard extends ConsumerStatefulWidget {
  const TaskAskCard({
    super.key,
    required this.task,
    required this.device,
    required this.crewmateId,
  });

  final CrewmateTask task;
  final MacDevice device;
  final String crewmateId;

  @override
  ConsumerState<TaskAskCard> createState() => _TaskAskCardState();
}

class _TaskAskCardState extends ConsumerState<TaskAskCard> {
  bool _sending = false;
  Object? _error;

  Future<void> _answer({String? key, String? text}) async {
    final ask = widget.task.ask;
    if (ask == null || _sending) return;
    setState(() {
      _sending = true;
      _error = null;
    });
    try {
      final mux = await requireMuxOf(ref, widget.device);
      final resp = await withCommandId(
        'ask:${widget.crewmateId}:${ask.id}',
        (commandId) => mux.call('crewmate_answer', {
          ...ask.answerArgs(widget.crewmateId, key: key, text: text),
          'command_id': commandId,
        }),
      );
      if (resp['ok'] != true) {
        throw HostRefusal.fromReply(resp);
      }
      ref.invalidate(crewmateTasksProvider((widget.device, widget.crewmateId)));
    } on Object catch (e) {
      // The card stays, with what the server said: the agent is still waiting.
      if (mounted) setState(() => _error = e);
    } finally {
      if (mounted) setState(() => _sending = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final ask = widget.task.ask;
    if (ask == null || !ask.isOpen) return const SizedBox.shrink();
    final c = AtlasColors.of(context);
    return CrewmateCardFrame(
      children: [
        Text(
          ask.question,
          style: Theme.of(context).textTheme.bodyMedium!
              .copyWith(fontWeight: FontWeight.w600, color: c.text),
        ),
        for (final o in ask.options) ...[
          const SizedBox(height: Space.sm),
          _option(c, o),
        ],
        // The app's own last option, whatever `allow_text` says: the agent's list is never the only way out.
        const SizedBox(height: Space.sm),
        OtherChoice(
          busy: _sending,
          onSubmit: (text) => _answer(text: text),
        ),
        if (_error != null) ...[
          const SizedBox(height: Space.sm),
          CardError(_error!),
        ],
      ],
    );
  }

  Widget _option(AtlasColors c, AskOption o) => InkWell(
    borderRadius: BorderRadius.circular(10),
    onTap: _sending ? null : () => _answer(key: o.key),
    child: Container(
      width: double.infinity,
      padding: const EdgeInsets.symmetric(
        horizontal: Space.md,
        vertical: Space.md,
      ),
      decoration: BoxDecoration(
        border: Border.all(color: c.borderSubtle),
        borderRadius: BorderRadius.circular(10),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            o.title,
            style: Theme.of(context).textTheme.bodyLarge!
                .copyWith(color: c.text),
          ),
          if (o.subtitle != null)
            Text(
              o.subtitle!,
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.muted),
            ),
        ],
      ),
    ),
  );
}
