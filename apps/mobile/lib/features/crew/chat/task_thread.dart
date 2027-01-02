/// One exchange of the crewmate chat: the day label, your prompt, the crewmate's reply (steps,
/// result), an inline approval and the task action card, as a column in the thread.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/features/crew/crew_updating.dart';

import 'package:atlas_mobile/features/crew/crew_budget.dart';
import 'package:atlas_mobile/features/crew/crew_delegation.dart';
import 'package:atlas_mobile/features/crew/chat/task_notes.dart';
import 'package:atlas_mobile/core/protocol/approval_answered.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_author.dart';
import 'package:atlas_mobile/core/protocol/crew_people.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/markdown/atlas_markdown.dart';
import 'package:atlas_mobile/core/ui/motion_size.dart';
import 'package:atlas_mobile/features/crew/chat/author_text.dart';
import 'package:atlas_mobile/features/crew/chat/follow_menu.dart';
import 'package:atlas_mobile/features/agents/timeline/chat_messages.dart'
    show AgentWords;
import 'package:atlas_mobile/features/crew/chat/presence_row.dart'
    show initialsOf;
import 'package:atlas_mobile/features/crew/chat/action_card.dart';
import 'package:atlas_mobile/features/crew/chat/approval_bubble.dart';
import 'package:atlas_mobile/features/crew/permissions/approval_actions.dart';
import 'package:atlas_mobile/features/crew/widgets/approval_parts.dart';
import 'package:atlas_mobile/features/crew/widgets/read_only_chip.dart';
import 'package:atlas_mobile/features/crew/chat/ask_card.dart';
import 'package:atlas_mobile/features/crew/chat/review_card.dart';
import 'package:atlas_mobile/features/crew/chat/watch_pr_row.dart';
import 'package:atlas_mobile/features/crew/chat/step_views.dart';
import 'package:atlas_mobile/features/crew/chat/tool_rows.dart';
import 'package:atlas_mobile/features/crew/chat/voice_answer.dart';
import 'package:atlas_mobile/features/crew/chat/task_images.dart';
import 'package:atlas_mobile/features/crew/chat_motion.dart';
import 'package:atlas_mobile/features/crew/run/crew_run_provider.dart';
import 'package:atlas_mobile/features/crew/run/run_activity.dart';
import 'package:atlas_mobile/features/crew/steps.dart';

/// The mark under a message that did not come from this phone: an icon, read aloud as where it came from.
typedef SourceMark = ({IconData icon, String label});

SourceMark? _markOf(
  AppLocalizations l,
  CrewmateTask task,
  List<CrewmateEntry> crewmates,
) {
  final by = delegatedByText(l, task, crewmates);
  if (by != null) return (icon: Icons.desktop_mac_rounded, label: by);
  return task.source == 'mobile' ? null : _sourceMark(l, task.source);
}

SourceMark _sourceMark(AppLocalizations l, String s) => switch (s) {
  'routine' => (
    icon: Icons.schedule_rounded,
    label: l.mobile_crew_chat_task_thread_source_routine,
  ),
  'desktop' => (
    icon: Icons.desktop_mac_rounded,
    label: l.mobile_crew_chat_task_thread_source_desktop,
  ),
  _ => (
    icon: Icons.desktop_mac_rounded,
    label: l.mobile_crew_chat_task_thread_source_other,
  ),
};

class CrewmateTaskPair extends StatelessWidget {
  const CrewmateTaskPair({
    super.key,
    required this.task,
    this.enter = false,
    this.day,
    required this.crewmateId,
    required this.device,
    required this.look,
    required this.expanded,
    required this.onToggle,
    this.pendingApproval,
    this.answeredApproval,
    this.onAnswer,
    this.voiceAnswer,
    this.loadInput,
    this.crewmateName = '',
    this.recent = false,
    this.crewmates = const [],
    this.onRunAgain,
    this.people,
  });

  final CrewmateTask task;

  /// Sends the task again as a new one that may change things (the card under a read-only task that was refused calls).
  /// Null: the card is not offered (a view that cannot send).
  final void Function(CrewmateTask task)? onRunAgain;

  /// The people of the server: with more than one of them the thread names who wrote each message (#1316).
  final CrewPeople? people;

  /// One of the newest few exchanges: its tool rows are read back when the phone did not see them run.
  final bool recent;

  /// It turned up while the thread was open: the exchange arrives (ChatAppear, and its space opens up) instead
  /// of just being there. History is never `enter`.
  final bool enter;

  /// The day separator to show above this exchange, when it starts a day.
  final String? day;
  final String crewmateId;
  final MacDevice device;
  final Map<String, dynamic>? look;
  final bool expanded;
  final VoidCallback onToggle;
  final CrewmatePendingApproval? pendingApproval;

  /// A call of this task that another person answered first, kept as a resolved card (#1315).
  final (CrewmatePendingApproval, ApprovalAnswered)? answeredApproval;
  final ApprovalAnswerer? onAnswer;

  /// Voice answer to [pendingApproval], null when the crew has voice off.
  final VoiceAnswerer? voiceAnswer;

  /// Reads the whole input of a call whose event left it out for being large (`agent_approval_input`).
  final ApprovalInputLoader? loadInput;
  final String crewmateName;

  /// The crewmates of this server, to name who delegated the task and who it waits for (#694).
  final List<CrewmateEntry> crewmates;

  @override
  Widget build(BuildContext context) {
    final exchange = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (day != null)
          Padding(
            padding: const EdgeInsets.only(top: Space.md, bottom: 2),
            child: Center(
              child: Text(
                day!,
                style: Theme.of(context).textTheme.bodyMedium!.copyWith(
                  color: AtlasColors.of(context).muted,
                  fontWeight: FontWeight.w500,
                ),
              ),
            ),
          ),
        _UserBubble(
          task: task,
          enter: enter,
          crewmates: crewmates,
          people: people,
        ),
        if (task.readOnly)
          const Padding(
            padding: EdgeInsets.only(top: Space.xs),
            child: Align(
              alignment: Alignment.centerRight,
              child: ReadOnlyChip(),
            ),
          ),
        TaskImageRow(
          images: task.ownerImages,
          taskId: task.id,
          device: device,
          crewmateId: crewmateId,
        ),
        _CrewmateBubble(
          task: task,
          enter: enter,
          delay: const Duration(milliseconds: 110),
          expanded: expanded,
          onToggle: onToggle,
          device: device,
          crewmateId: crewmateId,
          recent: recent,
          asked: pendingApproval != null,
          crewmates: crewmates,
        ),
        // The captures the agent took, under what it said (a done task; a waiting one shows them on its card).
        if (task.state != 'waiting_action')
          TaskImageRow(
            images: task.agentImages,
            taskId: task.id,
            device: device,
            crewmateId: crewmateId,
            alignEnd: false,
            hideSaid: true,
          ),
        // A read-only task that was refused calls: what hostd did, and the way to run it again with changes allowed.
        if (task.readOnly &&
            task.readOnlyRefused > 0 &&
            onRunAgain != null &&
            const {'done', 'failed'}.contains(task.state))
          ReadOnlyRefusedCard(
            refused: task.readOnlyRefused,
            onRunAgain: () => onRunAgain!(task),
          ),
        TaskNotes(
          task: task,
          device: device,
          crewmateId: crewmateId,
          crewmateName: crewmateName,
        ),
        // What the finished task changed and proved: branch, pull request, gate, files.
        if (task.review != null &&
            const {'done', 'failed', 'cancelled'}.contains(task.state))
          TaskReviewCard(review: task.review!),
        if (task.review?.prUrl != null && task.state == 'done')
          for (final b in crewmates.where((b) => b.id == crewmateId))
            WatchPrRow(
              url: task.review!.prUrl!,
              device: device,
              crewmateId: crewmateId,
              crewmateName: b.name,
              triggers: b.triggers,
            ),

        // ── approval bubble (inline with task) ─────────────────────────
        if (pendingApproval != null) ...[
          const SizedBox(height: Space.xs),
          CrewmateApprovalBubble(
            look: look,
            approval: pendingApproval!,
            crewmateName: crewmateName,
            onAnswer: onAnswer ?? (_) async {},
            voiceAnswer: voiceAnswer,
            loadInput: loadInput,
          ),
        ],

        if (answeredApproval != null) ...[
          const SizedBox(height: Space.xs),
          CrewmateAnsweredApprovalBubble(
            look: look,
            approval: answeredApproval!.$1,
            answered: answeredApproval!.$2,
          ),
        ],

        // ── action card (waiting_action state) ─────────────────────────
        if (task.state == 'waiting_action' && task.action != null) ...[
          const SizedBox(height: Space.xs),
          TaskActionCard(task: task, device: device, crewmateId: crewmateId),
        ],

        // ── ask_user: the agent is blocked on a question ───────────────
        if (task.ask?.isOpen ?? false) ...[
          const SizedBox(height: Space.xs),
          TaskAskCard(task: task, device: device, crewmateId: crewmateId),
        ],

        // ── add_trigger resolved note ──────────────────────────────────
        // Once the task is no longer waiting (done/running/etc.) and it had
        // an add_trigger action, show the one-line resolution note.
        if (task.state != 'waiting_action' &&
            task.action?.kind == 'add_trigger') ...[
          const SizedBox(height: Space.xs),
          _AddTriggerNote(added: task.state != 'cancelled'),
        ],

        const SizedBox(height: Space.sm),
      ],
    );
    return enter ? ChatGrow(child: exchange) : exchange;
  }
}

class _UserBubble extends StatelessWidget {
  const _UserBubble({
    required this.task,
    this.enter = false,
    this.crewmates = const [],
    this.people,
  });
  final CrewmateTask task;
  final bool enter;
  final List<CrewmateEntry> crewmates;
  final CrewPeople? people;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    // Another agent's words are never put in the person's bubble.
    if (task.from case final from?) {
      return Padding(
        padding: const EdgeInsets.only(top: Space.sm),
        child: AgentWords(from, task.prompt),
      );
    }
    return Padding(
      padding: const EdgeInsets.only(top: Space.sm, left: 64),
      child: Align(
        alignment: Alignment.centerRight,
        child: ChatAppear(
          fromRight: true,
          play: enter,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.end,
            mainAxisSize: MainAxisSize.min,
            children: [
              // A person outside the crew is named on a one-person server too: the owner must know who is asking (#1317).
              if (task.author != null &&
                  ((people?.shared ?? false) ||
                      task.author!.kind == AuthorKind.endUser))
                AuthorLine(
                  text: askedLine(context.l10n, task.author!, people),
                  // The person's own name: "(via Koatla)" is not a word of it.
                  initials: initialsOf(
                    task.author!.kind == AuthorKind.endUser
                        ? task.author!.name
                        : authorNamed(context.l10n, task.author!, people),
                  ),
                ),
              _Bubble(
                mine: true,
                mark: _markOf(context.l10n, task, crewmates),
                child: Text(
                  task.prompt,
                  style: Theme.of(context).textTheme.titleMedium!.copyWith(
                    color: c.onAccent,
                    height: 1.4,
                    fontWeight: FontWeight.w400,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Who wrote the message under it, in a chat shared by several people (#1316): initials and the line ("Asked by Luan").
class AuthorLine extends StatelessWidget {
  const AuthorLine({super.key, required this.text, required this.initials});

  final String text;
  final String initials;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Padding(
      padding: const EdgeInsets.only(bottom: Space.xs, right: Space.xs),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          CircleAvatar(
            radius: 10,
            backgroundColor: c.raised,
            child: Text(
              initials,
              style: Theme.of(context).textTheme.labelSmall!
                  .copyWith(color: c.text, fontWeight: FontWeight.w700),
            ),
          ),
          const SizedBox(width: Space.xs),
          Flexible(
            child: Text(
              text,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.muted, fontWeight: FontWeight.w600),
            ),
          ),
        ],
      ),
    );
  }
}

class _CrewmateBubble extends ConsumerStatefulWidget {
  const _CrewmateBubble({
    required this.task,
    this.enter = false,
    this.delay = Duration.zero,
    required this.expanded,
    required this.onToggle,
    required this.device,
    required this.crewmateId,
    required this.recent,
    required this.asked,
    this.crewmates = const [],
  });
  final bool asked;
  final List<CrewmateEntry> crewmates;
  final bool enter;
  final Duration delay;
  final CrewmateTask task;
  final bool expanded;
  final VoidCallback onToggle;
  final MacDevice device;
  final String crewmateId;
  final bool recent;

  @override
  ConsumerState<_CrewmateBubble> createState() => _CrewmateBubbleState();
}

class _CrewmateBubbleState extends ConsumerState<_CrewmateBubble> {
  @override
  void initState() {
    super.initState();
    if (!widget.recent || widget.task.state == 'queued') return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      ref
          .read(crewRunProvider(widget.device).notifier)
          .ensure(widget.crewmateId, widget.task.id);
    });
  }

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final task = widget.task;
    final device = widget.device;
    final crewmateId = widget.crewmateId;
    final crewmates = widget.crewmates;
    final recent = widget.recent;
    final expanded = widget.expanded;
    final onToggle = widget.onToggle;
    // A server that says what it is doing draws the run itself; any other keeps the steps it always had.
    final rich =
        task.state != 'queued' &&
        ref.watch(
          crewRunProvider(device).select((m) => m[task.id]?.rich ?? false),
        );

    Widget content;
    switch (task.state) {
      case 'queued':
        content = Consumer(
          builder: (context, ref, _) => Text(
            ref.watch(crewUpdatingProvider(device))
                ? context.l10n.mobile_crew_status_waits_update(device.name)
                : task.preparing != null
                ? context.l10n.mobile_crew_chat_task_downloading(
                    task.preparing!,
                  )
                : '${task.queuedLabel(context.l10n)}…',
            style: Theme.of(context).textTheme.bodyLarge!
                .copyWith(color: c.muted),
          ),
        );

      case 'running':
        final groups = stepGroups(
          task.steps,
          true,
          groupOf: (s) => s.group,
          fallback: task.title,
        );
        content = TaskToolRows(
          device: device,
          crewmateId: crewmateId,
          taskId: task.id,
          recent: true,
          fallback: StepGroupsView(
            groups: groups,
            running: true,
            startedAt: task.startedAt,
            expanded: expanded,
            onToggle: onToggle,
          ),
        );
        // The reply as the crewmate writes it, under what it is doing; the settled reply replaces it.
        content = Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            content,
            LiveReply(device: device, crewmateId: crewmateId, taskId: task.id),
          ],
        );
        // A task that delegated with `wait` says who it waits for, under its steps.
        final waiting = waitingForText(context.l10n, task, crewmates);
        if (waiting != null) {
          content = Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              content,
              const SizedBox(height: Space.xs),
              Text(
                waiting,
                style: Theme.of(context).textTheme.bodySmall!
                    .copyWith(color: c.muted),
              ),
            ],
          );
        }

      case 'failed':
        content = Text(
          taskErrorText(context.l10n, task) ??
              context.l10n.mobile_crew_chat_task_failed,
          style: Theme.of(context).textTheme.bodyLarge!
              .copyWith(color: c.error),
        );

      case 'cancelled':
        content = Text(
          task.errorCode == stoppedCode || task.errorCode == accountsAtLimitCode
              ? taskErrorText(context.l10n, task)!
              : context.l10n.mobile_crew_chat_task_cancelled,
          style: Theme.of(context).textTheme.bodyLarge!
              .copyWith(color: c.muted),
        );

      case 'waiting_action':
        content = Text(
          context.l10n.mobile_crew_chat_task_waiting_input,
          style: Theme.of(context).textTheme.bodyLarge!
              .copyWith(color: c.muted),
        );

      case 'done':
        final groups = stepGroups(
          task.steps,
          false,
          groupOf: (s) => s.group,
          fallback: task.title,
        );
        content = Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (!rich && (groups.isNotEmpty || recent))
              TaskToolRows(
                device: device,
                crewmateId: crewmateId,
                taskId: task.id,
                recent: recent,
                gap: Space.sm,
                fallback: groups.isEmpty
                    ? const SizedBox.shrink()
                    : Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          StepGroupsView(
                            groups: groups,
                            running: false,
                            startedAt: task.startedAt,
                            expanded: expanded,
                            onToggle: onToggle,
                          ),
                          const SizedBox(height: Space.sm),
                        ],
                      ),
              ),
            _CrewmateBubbleResult(task: task),
            // On a server with several accounts for its engine, the one that carried the task.
            if (task.ranOn != null)
              Padding(
                padding: const EdgeInsets.only(top: Space.xs),
                child: Text(
                  context.l10n.mobile_crew_accounts_ran_on(
                    task.ranOn!.isEmpty
                        ? context.l10n.mobile_crew_accounts_default
                        : task.ranOn!,
                  ),
                  style: Theme.of(context).textTheme.bodySmall!
                      .copyWith(color: c.muted),
                ),
              ),
          ],
        );

      default: // a state a newer crew server added
        content = Text(
          context.l10n.mobile_crew_unknown_update,
          style: Theme.of(context).textTheme.bodyLarge!
              .copyWith(color: c.muted),
        );
    }

    return _framed(context, content, rich);
  }

  /// The reply in its bubble, with the run drawn above it when the server says what it is doing.
  Widget _framed(BuildContext context, Widget content, bool rich) {
    final task = widget.task;
    final device = widget.device;
    final crewmateId = widget.crewmateId;
    // The task's menu (follow how it ends) while it has not ended; the room of the empty side otherwise.
    final menu = SizedBox(
      width: 48,
      child: const {'queued', 'running', 'waiting_action'}.contains(task.state)
          ? TaskFollowMenu(device: device, taskId: task.id)
          : null,
    );
    Widget? activity;
    if (rich) {
      activity = Padding(
        padding: const EdgeInsets.only(top: Space.sm),
        child: RunActivity(
          device: device,
          crewmateId: crewmateId,
          task: task,
          asked: widget.asked,
        ),
      );
      // Running, the activity is the whole reply; settled, the reply follows it.
      if (task.state == 'running') {
        return Row(
          crossAxisAlignment: CrossAxisAlignment.end,
          children: [
            Expanded(child: activity),
            menu,
          ],
        );
      }
    }

    // The crewmate's bubble: left, soft surface, its face beside the last line. The
    // content changes size smoothly as the task runs, steps come in and the reply lands.
    final bubble = Padding(
      padding: const EdgeInsets.only(top: Space.sm),
      child: ChatAppear(
        fromRight: false,
        play: widget.enter,
        delay: widget.delay,
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.end,
          children: [
            Flexible(
              child: _Bubble(
                mine: false,
                child: MotionSize(
                  duration: Motion.slow,
                  alignment: Alignment.topLeft,
                  child: AnimatedSwitcher(
                    duration: Motion.normal,
                    layoutBuilder: (current, previous) => Stack(
                      alignment: Alignment.topLeft,
                      children: [...previous, ?current],
                    ),
                    child: KeyedSubtree(
                      key: ValueKey(task.state),
                      child: content,
                    ),
                  ),
                ),
              ),
            ),
            menu,
          ],
        ),
      ),
    );
    if (activity == null) return bubble;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [activity, bubble],
    );
  }
}

/// A modern chat bubble: big radius everywhere, a smaller one on the corner that points
/// to its sender, the time tucked under the text.
class _Bubble extends StatelessWidget {
  const _Bubble({required this.mine, required this.child, this.mark});
  final bool mine;

  /// Where a message of yours came from when not this phone.
  final SourceMark? mark;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Container(
      padding: const EdgeInsets.symmetric(
        horizontal: Space.lg,
        vertical: Space.md,
      ),
      decoration: BoxDecoration(
        color: mine ? c.accent : c.raised,
        borderRadius: BorderRadius.circular(24),
      ),
      child: mark == null
          ? child
          : Column(
              crossAxisAlignment: CrossAxisAlignment.end,
              mainAxisSize: MainAxisSize.min,
              children: [
                child,
                const SizedBox(height: Space.xs),
                Icon(
                  mark!.icon,
                  semanticLabel: mark!.label,
                  size: 12,
                  color: c.onAccent.withValues(alpha: .45),
                ),
              ],
            ),
    );
  }
}

class _CrewmateBubbleResult extends StatefulWidget {
  const _CrewmateBubbleResult({required this.task});
  final CrewmateTask task;
  @override
  State<_CrewmateBubbleResult> createState() => _CrewmateBubbleResultState();
}

class _CrewmateBubbleResultState extends State<_CrewmateBubbleResult> {
  bool _showFull = false;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final isSummarized =
        widget.task.summarized && widget.task.replyFull != null;
    final shown = _showFull && isSummarized
        ? widget.task.replyFull!
        : (widget.task.result ?? '');
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        AtlasMarkdown(
          shown,
          style: Theme.of(context).textTheme.titleMedium!.copyWith(
            color: c.text,
            height: 1.45,
            fontWeight: FontWeight.w400,
          ),
        ),
        if (isSummarized) ...[
          const SizedBox(height: Space.sm),
          GestureDetector(
            onTap: () => setState(() => _showFull = !_showFull),
            child: Text(
              _showFull
                  ? context.l10n.mobile_crew_chat_task_show_summary
                  : context.l10n.mobile_crew_chat_task_see_full_reply,
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.accent),
            ),
          ),
        ],
      ],
    );
  }
}

/// One-line note shown after an add_trigger action is answered.
class _AddTriggerNote extends StatelessWidget {
  const _AddTriggerNote({required this.added});
  final bool added;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 2),
      child: Row(
        children: [
          const SizedBox(width: 36),
          Icon(
            added ? Icons.check_circle_outline : Icons.remove_circle_outline,
            size: 13,
            color: added ? c.success : c.faint,
          ),
          const SizedBox(width: Space.xs),
          Text(
            added
                ? context.l10n.mobile_crew_chat_task_automation_added
                : context.l10n.mobile_crew_chat_task_automation_not_added,
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: added ? c.success : c.muted),
          ),
        ],
      ),
    );
  }
}
