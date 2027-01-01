/// "Crewmate wants to run a tool": the bubble that carries the answers (Allow once, Allow for this task, Deny) in the
/// chat thread.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/features/chat/approval_title.dart';
import 'package:atlas_mobile/core/protocol/approval_answered.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/attention_card.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/text_scale.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_avatar.dart';
import 'package:atlas_mobile/features/crew/chat/author_text.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';
import 'package:atlas_mobile/features/crew/chat/voice_answer.dart';
import 'package:atlas_mobile/features/crew/permissions/approval_actions.dart';
import 'package:atlas_mobile/features/crew/permissions/mode_text.dart';
import 'package:atlas_mobile/features/crew/widgets/approval_parts.dart';

class CrewmateApprovalBubble extends StatelessWidget {
  const CrewmateApprovalBubble({
    super.key,
    required this.look,
    required this.approval,
    required this.crewmateName,
    required this.onAnswer,
    this.voiceAnswer,
    this.loadInput,
  });

  final Map<String, dynamic>? look;
  final CrewmatePendingApproval approval;
  final String crewmateName;
  final ApprovalAnswerer onAnswer;

  /// Voice answer to this approval (hostd decides what the words mean); null when the crew has voice off.
  final VoiceAnswerer? voiceAnswer;

  /// Reads the whole input of a call whose event left it out for being large (`agent_approval_input`).
  final ApprovalInputLoader? loadInput;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: Space.xs),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.end,
        children: [
          Crewmate(
            seed: approval.paneKey,
            look: look,
            state: CrewState.needsYou,
            size: 30,
          ),
          const SizedBox(width: Space.sm),
          Flexible(
            child: ApprovalInputScope(
              pane: approval.paneKey,
              req: approval.req,
              omitted: approval.inputOmitted,
              load: loadInput,
              builder: (context, input, failed, retry) => AttentionCard(
                bubble: true,
                strength: AttentionStrength.firm,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    ApprovalToolLine(
                      approval: approval,
                      weight: FontWeight.w600,
                      flexible: true,
                    ),
                    const SizedBox(height: Space.sm),
                    ApprovalInputPreview(
                      input: input,
                      failed: failed,
                      retry: retry,
                      toolInput: approval.toolInput,
                    ),
                    if (approval.rail != null) ...[
                      const SizedBox(height: Space.sm),
                      ApprovalRailNote(approval.rail!),
                    ],
                    ApprovalHeldNotes(approval),
                    const SizedBox(height: Space.sm),
                    ApprovalActions(
                      approval: approval,
                      crewmateName: crewmateName,
                      onAnswer: onAnswer,
                      input: input,
                      loadInput: loadInput,
                      voiceAnswer: voiceAnswer,
                    ),
                  ],
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// A call another person answered first (#1315): the card stays in the thread, resolved, naming who answered, when and what
/// they decided ("Answered by Ana · 14:02 · Allowed"), with nothing left to press.
class CrewmateAnsweredApprovalBubble extends StatelessWidget {
  const CrewmateAnsweredApprovalBubble({
    super.key,
    required this.look,
    required this.approval,
    required this.answered,
  });

  final Map<String, dynamic>? look;
  final CrewmatePendingApproval approval;
  final ApprovalAnswered answered;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final command = approvalCommand(approval);
    final time = answeredClock(answered.at);
    // At the larger text sizes the face goes above the card: beside it the card is left too narrow and each line holds one
    // or two words.
    final large = isLargeText(context);
    final face = Crewmate(
      seed: approval.paneKey,
      look: look,
      state: CrewState.idle,
      size: 30,
    );
    final card = AttentionCard(
      bubble: true,
      tone: AttentionTone.info,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(
                answered.allow
                    ? Icons.check_circle_outline_rounded
                    : Icons.block_rounded,
                size: 14,
                color: answered.allow ? c.success : c.error,
              ),
              const SizedBox(width: Space.xs),
              Flexible(
                child: Text(
                  approvalTitle(l, approval.toolName, approval.toolInput),
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: Theme.of(context).textTheme.bodyMedium!
                      .copyWith(color: c.text, fontWeight: FontWeight.w600),
                ),
              ),
            ],
          ),
          if (command != null) ...[
            const SizedBox(height: Space.sm),
            ApprovalCommandPreview(command, maxHeight: 96),
          ],
          const SizedBox(height: Space.sm),
          Text(
            answered.device == null
                ? (answered.allow
                      ? l.mobile_crew_approval_resolved_allow(
                          answered.name,
                          time,
                        )
                      : l.mobile_crew_approval_resolved_deny(
                          answered.name,
                          time,
                        ))
                : (answered.allow
                      ? l.mobile_crew_people_resolved_allow(
                          answered.name,
                          time,
                          deviceName(l, answered.device!),
                        )
                      : l.mobile_crew_people_resolved_deny(
                          answered.name,
                          time,
                          deviceName(l, answered.device!),
                        )),
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
        ],
      ),
    );
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: Space.xs),
      child: large
          ? Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                face,
                const SizedBox(height: Space.xs),
                card,
              ],
            )
          : Row(
              crossAxisAlignment: CrossAxisAlignment.end,
              children: [
                face,
                const SizedBox(width: Space.sm),
                Flexible(child: card),
              ],
            ),
    );
  }
}
