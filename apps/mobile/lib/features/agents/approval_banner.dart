import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/features/chat/approval_title.dart';
import 'package:atlas_mobile/features/chat/risk_lines.dart';
import 'package:atlas_mobile/core/protocol/agent_approval.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/attention_card.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/widgets/approval_parts.dart';

class ApprovalBanner extends StatelessWidget {
  const ApprovalBanner({
    super.key,
    required this.approval,
    required this.onAnswer,
    this.loadInput,
  });
  final AgentApproval approval;
  final void Function(bool allow) onAnswer;

  /// Reads the whole input of a call whose event left it out for being large (`agent_approval_input`).
  final ApprovalInputLoader? loadInput;

  @override
  Widget build(BuildContext context) => ApprovalInputScope(
    pane: approval.paneKey,
    req: approval.req,
    omitted: approval.inputOmitted,
    load: loadInput,
    builder: (context, input, failed, retry) =>
        _banner(context, input, failed, retry),
  );

  Widget _banner(
    BuildContext context,
    ApprovalInput input,
    bool failed,
    VoidCallback retry,
  ) {
    final l = context.l10n;
    final omitted = input.omitted;
    // hostd leaves a very large input out of its event (`tool_input_omitted`) and the whole of it is read from hostd.
    final detail = omitted == null
        ? approvalFullText(approval.toolInput)
        : input.loaded
        ? approvalFullText(input.full)
        : failed
        ? l.mobile_crew_approval_input_failed
        : l.mobile_crew_approval_input_loading;
    return SizedBox(
      width: double.infinity,
      child: AttentionCard(
        strength: AttentionStrength.loud,
        radius: BorderRadius.circular(Space.radius),
        margin: const EdgeInsets.fromLTRB(12, 0, 12, 8),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(
                  Icons.shield_outlined,
                  size: 18,
                  color: AtlasColors.of(context).warning,
                ),
                const SizedBox(width: Space.sm),
                Expanded(
                  child: Text(
                    approvalTitle(
                      context.l10n,
                      approval.toolName,
                      approval.toolInput,
                    ),
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontWeight: FontWeight.w600),
                  ),
                ),
              ],
            ),
            const SizedBox(height: Space.sm),
            if (omitted != null) ...[
              Text(
                l.mobile_crew_approval_input_large(
                  omitted.bytes,
                  omitted.digest,
                ),
                style: Theme.of(context).textTheme.bodySmall!
                    .copyWith(color: AtlasColors.of(context).muted),
              ),
              const SizedBox(height: Space.xs),
            ],
            // The command can be long: it scrolls inside a box that never takes more than
            // a quarter of the screen, so Deny and Allow stay in reach.
            ApprovalScrollBox(
              maxHeight: (MediaQuery.sizeOf(context).height * .25).clamp(
                48.0,
                120.0,
              ),
              child: SelectableText(
                detail,
                style: Theme.of(context).textTheme.bodySmall!.copyWith(
                  color: AtlasColors.of(context).text,
                  fontFamily: monoFamily,
                  fontFamilyFallback: monoFallback,
                ),
              ),
            ),
            RiskLines(omitted == null ? approval.toolInput : input.full),
            const SizedBox(height: Space.sm),
            Align(
              alignment: Alignment.centerRight,
              child: Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  if (failed && omitted != null)
                    TextButton(
                      onPressed: retry,
                      child: Text(l.mobile_crew_approval_input_retry),
                    ),
                  OutlinedButton(
                    onPressed: () => onAnswer(false),
                    child: Text(context.l10n.mobile_crew_approval_deny),
                  ),
                  FilledButton(
                    onPressed: input.canAllow ? () => onAnswer(true) : null,
                    child: Text(context.l10n.mobile_crew_delegation_allow),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}
