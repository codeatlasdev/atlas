/// What a person looks at before trusting a finished task: its branch and pull request, the gate's exit code as the
/// server saw it, the files and their lines, the captures, and a change to `.atlas/crew.yaml` (which steers the next
/// task on the repository, so it is the one thing a reviewer must not miss). Shown under the task's reply.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/links.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/chat/crewmate_card_frame.dart';

class TaskReviewCard extends StatelessWidget {
  const TaskReviewCard({super.key, required this.review});

  final TaskReview review;

  /// `+3 −1`, the lines of a file or of the whole task.
  static String lines(int additions, int deletions) =>
      '+$additions \u2212$deletions';

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final t = Theme.of(context).textTheme;
    final l10n = context.l10n;
    final mono = t.bodySmall!.copyWith(fontFamily: 'monospace', color: c.text);
    final profile = review.profileStatus;
    final gateColor = review.gatePassed || review.gateRunning
        ? c.text
        : c.error;
    return CrewmateCardFrame(
      children: [
        Text(
          l10n.mobile_crew_review_title,
          style: t.labelMedium!.copyWith(color: c.muted),
        ),
        if (profile != null) ...[
          const SizedBox(height: Space.xs),
          Semantics(
            container: true,
            child: Text(
              '${switch (profile) {
                'added' => l10n.mobile_crew_review_profile_added,
                'deleted' => l10n.mobile_crew_review_profile_deleted,
                _ => l10n.mobile_crew_review_profile_changed,
              }}${review.profileFields.isEmpty ? '' : ' (${review.profileFields.join(', ')})'}',
              style: t.bodyMedium!.copyWith(
                color: c.text,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
          Text(
            l10n.mobile_crew_review_profile_note,
            style: t.bodySmall!.copyWith(color: c.muted),
          ),
        ],
        const SizedBox(height: Space.xs),
        if (review.branch != null)
          _Row(
            label: l10n.mobile_crew_review_branch,
            child: Text(review.branch!, style: mono),
          ),
        if (review.prUrl != null)
          _Row(
            label: l10n.mobile_crew_review_pull_request,
            child: GestureDetector(
              onTap: () => openLink(Uri.parse(review.prUrl!)),
              child: Text(
                review.prUrl!,
                style: t.bodySmall!.copyWith(color: c.accent),
              ),
            ),
          ),
        if (review.hasGate)
          _Row(
            label: review.gatePassed
                ? l10n.mobile_crew_review_gate_passed
                : !review.gateRan
                ? l10n.mobile_crew_review_gate_not_run
                : review.gateRunning
                ? l10n.mobile_crew_review_gate_running
                : review.gateError != null
                ? l10n.mobile_crew_review_gate_error(review.gateError!)
                : review.gateExitCode == null
                ? l10n.mobile_crew_review_gate_ended
                : l10n.mobile_crew_review_gate_failed(review.gateExitCode!),
            labelColor: gateColor,
            child: Text(review.gateCommand!, style: mono),
          ),
        if (review.captures > 0)
          Text(
            l10n.mobile_crew_review_captures(review.captures),
            style: t.bodySmall!.copyWith(color: c.text),
          ),
        if (review.filesTotal > 0) ...[
          const SizedBox(height: Space.xs),
          Text(
            '${l10n.mobile_crew_review_files(review.filesTotal)}  '
            '${lines(review.additions, review.deletions)}',
            style: t.bodySmall!.copyWith(color: c.text),
          ),
          for (final f in review.files)
            Text(
              '${f.path}  ${lines(f.additions, f.deletions)}',
              style: mono.copyWith(color: c.muted),
            ),
          if (review.hiddenFiles > 0)
            Text(
              l10n.mobile_crew_review_files_more(review.hiddenFiles),
              style: t.bodySmall!.copyWith(color: c.muted),
            ),
        ],
      ],
    );
  }
}

class _Row extends StatelessWidget {
  const _Row({required this.label, required this.child, this.labelColor});

  final String label;
  final Color? labelColor;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final t = Theme.of(context).textTheme;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 2),
      child: Wrap(
        crossAxisAlignment: WrapCrossAlignment.center,
        spacing: Space.sm,
        children: [
          Text(
            label,
            style: t.bodySmall!.copyWith(color: labelColor ?? c.muted),
          ),
          child,
        ],
      ),
    );
  }
}
