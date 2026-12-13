/// How a person answers a crewmate's tool approval: Allow once (the primary), Allow for this task, Deny, each one
/// tap, and a way to add a comment the agent receives (a bottom sheet). There is no "always": no answer grants
/// standing access, and a call a rail held can only be allowed once.
library;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/chat/voice_answer.dart';
import 'package:atlas_mobile/features/crew/widgets/approval_parts.dart';
import 'package:atlas_mobile/features/crew/widgets/pill_buttons.dart';

/// One answer: allow or deny, how far an allow reaches, and the comment that goes with it.
class ApprovalDecision {
  const ApprovalDecision({
    required this.allow,
    this.scope = ApprovalScope.once,
    this.comment,
  });

  final bool allow;
  final ApprovalScope scope;
  final String? comment;
}

/// Answers an approval; resolves when hostd has taken the answer (or the screen has said why not).
typedef ApprovalAnswerer = Future<void> Function(ApprovalDecision decision);

/// The three answers as pills, and "Comment or more options" under them.
class ApprovalActions extends StatelessWidget {
  const ApprovalActions({
    super.key,
    required this.approval,
    required this.crewmateName,
    required this.onAnswer,
    this.input = const ApprovalInput(),
    this.loadInput,
    this.voiceAnswer,
    this.hPad = 14,
    this.vPad = 5,
    this.gap = 6,
  });

  final CrewmatePendingApproval approval;
  final String crewmateName;
  final ApprovalAnswerer onAnswer;

  /// Where the input of the call stands on this screen: Allow is off until the whole of an input that was left out of the
  /// event is on screen. Deny never waits.
  final ApprovalInput input;

  /// Reads the whole input for the answer sheet, which shows it too.
  final ApprovalInputLoader? loadInput;

  /// Sends what the person said to hostd, which decides what it means. Null: no "Answer by voice" (the crew has
  /// voice off, or the card is not answerable from here).
  final VoiceAnswerer? voiceAnswer;
  final double hPad;
  final double vPad;
  final double gap;

  Future<void> _more(BuildContext context, {String? comment}) async {
    final decision = await showApprovalAnswerSheet(
      context,
      approval: approval,
      crewmateName: crewmateName,
      loadInput: loadInput,
      comment: comment,
    );
    if (decision != null) await onAnswer(decision);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.end,
      children: [
        Wrap(
          alignment: WrapAlignment.end,
          crossAxisAlignment: WrapCrossAlignment.center,
          spacing: gap,
          runSpacing: 4,
          children: [
            OutlinePillButton(
              label: l.mobile_crew_approval_deny,
              danger: true,
              hPad: hPad,
              vPad: vPad,
              onPressed: () => onAnswer(const ApprovalDecision(allow: false)),
            ),
            if (approval.rail == null)
              OutlinePillButton(
                label: l.mobile_crew_approval_allow_task,
                hPad: hPad,
                vPad: vPad,
                onPressed: !input.canAllow
                    ? null
                    : () => onAnswer(
                        const ApprovalDecision(
                          allow: true,
                          scope: ApprovalScope.task,
                        ),
                      ),
              ),
            WarnPillButton(
              label: l.mobile_crew_approval_allow_once,
              hPad: hPad,
              vPad: vPad,
              onPressed: !input.canAllow
                  ? null
                  : () => onAnswer(const ApprovalDecision(allow: true)),
            ),
          ],
        ),
        TextButton(
          onPressed: () => _more(context),
          child: Text(l.mobile_crew_approval_more),
        ),
        // The words are only a comment to confirm: the sheet opens with them in the note, and nothing is
        // decided until a button in it is tapped.
        if (voiceAnswer != null)
          VoiceAnswer(
            kind: VoiceCardKind.approval,
            answer: voiceAnswer!,
            onComment: (text) => _more(context, comment: text),
          ),
      ],
    );
  }
}

/// The answer sheet: what is asked, the three answers at full width and an optional comment the agent receives
/// with the answer. Resolves with the decision, or null when it is dismissed.
Future<ApprovalDecision?> showApprovalAnswerSheet(
  BuildContext context, {
  required CrewmatePendingApproval approval,
  required String crewmateName,
  ApprovalInputLoader? loadInput,
  String? comment,
}) => showModalBottomSheet<ApprovalDecision>(
  context: context,
  isScrollControlled: true,
  useSafeArea: true,
  showDragHandle: true,
  builder: (_) => _AnswerSheet(
    approval: approval,
    crewmateName: crewmateName,
    loadInput: loadInput,
    comment: comment,
  ),
);

class _AnswerSheet extends StatefulWidget {
  const _AnswerSheet({
    required this.approval,
    required this.crewmateName,
    required this.loadInput,
    this.comment,
  });
  final CrewmatePendingApproval approval;
  final String crewmateName;
  final ApprovalInputLoader? loadInput;

  /// What was said by voice, put in the note for the person to read and confirm.
  final String? comment;

  @override
  State<_AnswerSheet> createState() => _AnswerSheetState();
}

class _AnswerSheetState extends State<_AnswerSheet> {
  late final _comment = TextEditingController(text: widget.comment);

  @override
  void dispose() {
    _comment.dispose();
    super.dispose();
  }

  void _answer(bool allow, [ApprovalScope scope = ApprovalScope.once]) =>
      Navigator.of(context).pop(
        ApprovalDecision(allow: allow, scope: scope, comment: _comment.text),
      );

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final approval = widget.approval;
    return ApprovalInputScope(
      pane: approval.paneKey,
      req: approval.req,
      omitted: approval.inputOmitted,
      load: widget.loadInput,
      builder: (context, input, failed, retry) =>
          _sheet(context, c, l, approval, input, failed, retry),
    );
  }

  Widget _sheet(
    BuildContext context,
    AtlasColors c,
    AppLocalizations l,
    CrewmatePendingApproval approval,
    ApprovalInput input,
    bool failed,
    VoidCallback retry,
  ) {
    return SingleChildScrollView(
      padding: EdgeInsets.fromLTRB(
        Space.xl,
        Space.sm,
        Space.xl,
        Space.xl + MediaQuery.viewInsetsOf(context).bottom,
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Semantics(
            header: true,
            child: Text(
              l.mobile_crew_approval_sheet_title(widget.crewmateName),
              style: Theme.of(context).textTheme.titleLarge,
            ),
          ),
          const SizedBox(height: Space.md),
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
          const SizedBox(height: Space.lg),
          TextField(
            key: const Key('approval-comment'),
            controller: _comment,
            minLines: 2,
            maxLines: 5,
            maxLength: approvalCommentMax,
            maxLengthEnforcement: MaxLengthEnforcement.enforced,
            buildCounter: (
              _, {
              required currentLength,
              required isFocused,
              maxLength,
            }) => null,
            textCapitalization: TextCapitalization.sentences,
            decoration: InputDecoration(
              labelText: l.mobile_crew_approval_comment_label,
              hintText: l.mobile_crew_approval_comment_hint,
            ),
          ),
          const SizedBox(height: Space.lg),
          FilledButton(
            key: const Key('approval-sheet-allow-once'),
            onPressed: input.canAllow ? () => _answer(true) : null,
            child: Text(l.mobile_crew_approval_allow_once),
          ),
          if (approval.rail == null) ...[
            const SizedBox(height: Space.sm),
            OutlinedButton(
              key: const Key('approval-sheet-allow-task'),
              onPressed: input.canAllow
                  ? () => _answer(true, ApprovalScope.task)
                  : null,
              child: Text(l.mobile_crew_approval_allow_task),
            ),
            Padding(
              padding: const EdgeInsets.only(top: Space.xs),
              child: Text(
                l.mobile_crew_approval_task_note,
                style: Theme.of(context).textTheme.bodySmall!
                    .copyWith(color: c.muted, height: 1.35),
              ),
            ),
          ],
          const SizedBox(height: Space.sm),
          OutlinedButton(
            key: const Key('approval-sheet-deny'),
            style: OutlinedButton.styleFrom(
              foregroundColor: c.error,
              side: BorderSide(color: c.error.withValues(alpha: .5)),
            ),
            onPressed: () => _answer(false),
            child: Text(l.mobile_crew_approval_deny),
          ),
        ],
      ),
    );
  }
}
