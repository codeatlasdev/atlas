/// The Crew tab's "Captain's call" card: a crewmate waiting on a tool approval, or a task parked on a card it
/// cannot get past alone (a guard refused it, a UI task without captures), answerable from the list. The second
/// shows the captures the agent took (tap to enlarge) and why it waits; Retry and Override answer in place, and a
/// tap on the card opens the chat, where a marked screenshot can be added to a retry.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/features/chat/approval_title.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/attention_card.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/text_scale.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_avatar.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';
import 'package:atlas_mobile/features/crew/chat/task_images.dart';
import 'package:atlas_mobile/features/crew/chat/voice_answer.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/permissions/approval_actions.dart';
import 'package:atlas_mobile/features/crew/permissions/mode_badge.dart';
import 'package:atlas_mobile/features/crew/widgets/approval_parts.dart';
import 'package:atlas_mobile/features/crew/widgets/pill_buttons.dart';

/// Whether [e] has something for the Captain's call: an approval, or a card that can be retried.
bool needsCaptain(CrewEntry e) =>
    e.crewmate.pendingApproval != null ||
    (e.crewmate.waitingTask?.retryable ?? false);

class NeedsYouCard extends StatelessWidget {
  const NeedsYouCard({
    super.key,
    required this.entry,
    required this.onAnswer,
    required this.onAnswerTask,
    required this.onTap,
    this.voiceAnswer,
    this.loadInput,
  });

  final CrewEntry entry;
  final ApprovalAnswerer onAnswer;

  /// Retry or Override (`retry` / `override`) for the waiting task's card.
  final void Function(String value) onAnswerTask;
  final VoidCallback onTap;

  /// Voice answer to the pending approval (hostd decides what the words mean); null when the crew has voice off.
  final VoiceAnswerer? voiceAnswer;

  /// Reads the whole input of a call whose event left it out for being large (`agent_approval_input`).
  final ApprovalInputLoader? loadInput;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final pa = entry.crewmate.pendingApproval;
    final task = entry.crewmate.waitingTask;

    // One button for the whole card, named for what it asks; Deny / Allow / Retry stay their own buttons
    // inside it. The InkWell's own tap node is dropped so the card is not announced twice.
    final l = context.l10n;
    final label = pa != null
        ? '${entry.crewmate.name}: ${approvalTitle(l, pa.toolName, pa.toolInput)}'
        : context.l10n.mobile_crew_list_needs_you_card_needs(
            entry.crewmate.name,
          );
    final name = Text(
      entry.crewmate.name,
      style: Theme.of(context).textTheme.bodyLarge!
          .copyWith(fontWeight: FontWeight.w700, color: c.text),
    );
    final mode = pa == null
        ? null
        : ModeBadge(
            mode: entry.crewmate.mode,
            fixed: !entry.crewmate.approvalSupported,
          );
    return Semantics(
      container: true,
      explicitChildNodes: true,
      button: true,
      label: label,
      onTap: onTap,
      child: InkWell(
        onTap: onTap,
        excludeFromSemantics: true,
        child: AttentionCard(
          margin: const EdgeInsets.symmetric(horizontal: Space.md, vertical: 3),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              // At the largest text sizes the mode pill goes under the name: beside it the name was left a few
              // letters wide and broke inside its word ("Nig" / "htly").
              Row(
                crossAxisAlignment: isLargeText(context)
                    ? CrossAxisAlignment.start
                    : CrossAxisAlignment.center,
                children: [
                  Crewmate(
                    seed: entry.crewmate.id,
                    look: entry.crewmate.look,
                    state: CrewState.needsYou,
                    size: 32,
                  ),
                  const SizedBox(width: Space.sm),
                  if (isLargeText(context))
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          name,
                          if (pa != null) ...[
                            const SizedBox(height: Space.xs),
                            mode!,
                          ],
                        ],
                      ),
                    )
                  else ...[
                    Expanded(child: name),
                    if (pa != null) ...[
                      const SizedBox(width: Space.sm),
                      Flexible(child: mode!),
                    ],
                  ],
                ],
              ),
              const SizedBox(height: Space.sm),
              if (pa != null)
                ApprovalInputScope(
                  pane: pa.paneKey,
                  req: pa.req,
                  omitted: pa.inputOmitted,
                  load: loadInput,
                  builder: (context, input, failed, retry) => Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      ApprovalToolLine(
                        approval: pa,
                        weight: FontWeight.w500,
                        flexible: true,
                      ),
                      const SizedBox(height: Space.sm),
                      ApprovalInputPreview(
                        input: input,
                        failed: failed,
                        retry: retry,
                        toolInput: pa.toolInput,
                      ),
                      if (pa.rail != null) ...[
                        const SizedBox(height: Space.sm),
                        ApprovalRailNote(pa.rail!),
                      ],
                      ApprovalHeldNotes(pa),
                      const SizedBox(height: Space.md),
                      ApprovalActions(
                        approval: pa,
                        crewmateName: entry.crewmate.name,
                        onAnswer: onAnswer,
                        input: input,
                        loadInput: loadInput,
                        voiceAnswer: voiceAnswer,
                        hPad: 16,
                        vPad: 6,
                        gap: 8,
                      ),
                    ],
                  ),
                )
              else if (task != null && task.retryable)
                ..._waiting(context, c, task),
            ],
          ),
        ),
      ),
    );
  }

  /// The card of a parked task: what it is, the agent's captures, the reasons, Retry / Override.
  List<Widget> _waiting(
    BuildContext context,
    AtlasColors c,
    CrewmateWaitingTask task,
  ) {
    final unproven = task.action.kind == 'prove_ui';
    final reasons = unproven
        ? [if (task.action.reason != null) task.action.reason!]
        : task.action.reasons;
    return [
      Text(
        unproven
            ? context.l10n.mobile_crew_chat_action_prove_ui_title
            : context.l10n.mobile_crew_chat_action_refused_title,
        style: Theme.of(context).textTheme.bodyMedium!
            .copyWith(fontWeight: FontWeight.w600, color: c.text),
      ),
      TaskImageRow(
        images: task.attachments,
        taskId: task.id,
        device: entry.device,
        crewmateId: entry.crewmate.id,
        alignEnd: false,
      ),
      const SizedBox(height: Space.sm),
      for (final r in reasons)
        Padding(
          padding: const EdgeInsets.only(bottom: 2),
          child: Text(
            '• $r',
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
        ),
      const SizedBox(height: Space.md),
      Row(
        children: [
          WarnPillButton(
            label: context.l10n.common_action_retry,
            onPressed: () => onAnswerTask('retry'),
          ),
          const SizedBox(width: Space.sm),
          OutlinePillButton(
            label: context.l10n.mobile_crew_chat_action_override,
            onPressed: () => onAnswerTask('override'),
          ),
        ],
      ),
    ];
  }
}
