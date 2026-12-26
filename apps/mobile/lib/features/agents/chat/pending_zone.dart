import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/protocol/agent_approval.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/motion_size.dart';
import 'package:atlas_mobile/features/agents/approval_banner.dart';
import 'package:atlas_mobile/features/crew/widgets/approval_parts.dart';

/// What waits for an answer sits above the composer: the permission prompt and the last
/// send error. With the keyboard up on a short phone it scrolls inside the room that is
/// left ([maxHeight]), so the composer, which is where the user types, never leaves the
/// screen. Arriving later, it grows from the composer's edge instead of shoving the
/// thread in one frame, and just is there under Reduce motion.
class PendingZone extends StatelessWidget {
  const PendingZone({
    super.key,
    required this.approval,
    required this.error,
    this.computer,
    required this.maxHeight,
    required this.onAnswer,
    this.loadInput,
  });

  final AgentApproval? approval;
  final Object? error;
  final String? computer;
  final double maxHeight;
  final void Function(AgentApproval approval, bool allow) onAnswer;

  /// Reads the whole input of a call whose event left it out for being large (`agent_approval_input`).
  final ApprovalInputLoader? loadInput;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final approval = this.approval;
    return MotionSize(
      duration: Motion.slow,
      alignment: Alignment.bottomCenter,
      child: approval == null && error == null
          ? const SizedBox(width: double.infinity)
          : ConstrainedBox(
              constraints: BoxConstraints(maxHeight: maxHeight),
              child: SingleChildScrollView(
                child: Column(
                  children: [
                    if (approval != null)
                      ApprovalBanner(
                        approval: approval,
                        onAnswer: (allow) => onAnswer(approval, allow),
                        loadInput: loadInput,
                      ),
                    if (error != null)
                      Padding(
                        padding: const EdgeInsets.symmetric(
                          horizontal: Space.md,
                        ),
                        child: ProblemLine(
                          error!,
                          computer: computer,
                          style: Theme.of(context).textTheme.bodySmall!
                              .copyWith(color: c.error),
                        ),
                      ),
                  ],
                ),
              ),
            ),
    );
  }
}
