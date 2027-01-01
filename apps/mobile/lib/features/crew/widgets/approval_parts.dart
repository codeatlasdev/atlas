/// The pieces every "this crewmate wants to run a tool" surface shares (the chat bubble and
/// the Crew tab's needs-you card): the tool line, the command preview and the rail note. The answer buttons are
/// `permissions/approval_actions.dart`.
library;

import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/features/chat/approval_title.dart';
import 'package:atlas_mobile/features/chat/risk_lines.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

/// The shell command the tool wants to run, when its input has one.
String? approvalCommand(CrewmatePendingApproval? approval) =>
    approvalCommandOf(approval?.toolInput);

/// The command of an input: its `command` when it has one as text.
String? approvalCommandOf(Object? input) =>
    input is Map && input['command'] is String
    ? input['command'] as String
    : null;

/// Reads the whole input of a held call from hostd (`agent_approval_input`): the pane, the request.
typedef ApprovalInputLoader = Future<Object?> Function(String pane, String req);

/// Where the input of a held call stands on this screen. A call whose event left its input out because it was too large
/// (`tool_input_omitted`, hostd's own field) is read from hostd; until it is on screen nobody can allow it ([canAllow]).
/// Deny never waits.
class ApprovalInput {
  const ApprovalInput({this.omitted, this.full, this.loaded = false});

  /// Set when the event left the input out.
  final ApprovalInputOmitted? omitted;

  /// The whole input, once read; [loaded] says it was (the input itself may be null).
  final Object? full;
  final bool loaded;

  /// Allow may be tapped: nothing was left out, or the whole input is on screen.
  bool get canAllow => omitted == null || loaded;
}

/// Reads the whole input of a held call whose event left it out, and gives [builder] where it stands. A call with nothing left
/// out reads nothing. With no [load] an omitted input cannot be read: Allow stays off.
class ApprovalInputScope extends StatefulWidget {
  const ApprovalInputScope({
    super.key,
    required this.pane,
    required this.req,
    required this.omitted,
    required this.load,
    required this.builder,
  });

  final String pane;
  final String req;
  final ApprovalInputOmitted? omitted;
  final ApprovalInputLoader? load;
  final Widget Function(
    BuildContext context,
    ApprovalInput input,
    bool failed,
    VoidCallback retry,
  )
  builder;

  @override
  State<ApprovalInputScope> createState() => _ApprovalInputScopeState();
}

class _ApprovalInputScopeState extends State<ApprovalInputScope> {
  ApprovalInput _input = const ApprovalInput();
  bool _failed = false;
  int _generation = 0;

  @override
  void initState() {
    super.initState();
    _start();
  }

  @override
  void didUpdateWidget(ApprovalInputScope old) {
    super.didUpdateWidget(old);
    if (old.req != widget.req || old.pane != widget.pane) _start();
  }

  void _start() {
    final omitted = widget.omitted;
    final load = widget.load;
    final mine = ++_generation;
    _input = ApprovalInput(omitted: omitted);
    _failed = omitted != null && load == null;
    if (omitted == null || load == null) return;
    load(widget.pane, widget.req).then(
      (full) {
        if (!mounted || mine != _generation) return;
        setState(
          () => _input = ApprovalInput(
            omitted: omitted,
            full: full,
            loaded: true,
          ),
        );
      },
      onError: (Object _) {
        if (!mounted || mine != _generation) return;
        setState(() => _failed = true);
      },
    );
  }

  void _retry() {
    setState(() {
      _failed = false;
      _start();
    });
  }

  @override
  Widget build(BuildContext context) =>
      widget.builder(context, _input, _failed, _retry);
}

/// What the tool wants to run, for a screen that shows it: the command of a normal input; for one hostd left out, its size and
/// digest and then the whole input once read (scrollable), or why Allow is off while it is not.
class ApprovalInputPreview extends StatelessWidget {
  const ApprovalInputPreview({
    super.key,
    required this.input,
    required this.failed,
    required this.retry,
    required this.toolInput,
  });

  final ApprovalInput input;
  final bool failed;
  final VoidCallback retry;

  /// The input the event carried (null when it was left out).
  final Object? toolInput;

  @override
  Widget build(BuildContext context) {
    final omitted = input.omitted;
    if (omitted == null) {
      // Every argument, in a box that scrolls: nobody allows what they have not seen.
      return toolInput == null
          ? const SizedBox.shrink()
          : Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                ApprovalCommandPreview(
                  approvalFullText(toolInput),
                  maxHeight: 240,
                ),
                RiskLines(toolInput),
              ],
            );
    }
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final note = Theme.of(context).textTheme.bodySmall!
        .copyWith(color: c.muted, height: 1.35);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          l.mobile_crew_approval_input_large(omitted.bytes, omitted.digest),
          style: note,
        ),
        const SizedBox(height: Space.xs),
        if (input.loaded) ...[
          ApprovalCommandPreview(approvalFullText(input.full), maxHeight: 240),
          RiskLines(input.full),
        ] else if (failed) ...[
          Text(l.mobile_crew_approval_input_failed, style: note),
          TextButton(
            onPressed: retry,
            child: Text(l.mobile_crew_approval_input_retry),
          ),
        ] else
          Text(l.mobile_crew_approval_input_loading, style: note),
      ],
    );
  }
}

// Characters that change what a line looks like without being part of it: C0 and C1 controls, zero-width and bidi marks,
// embeddings and isolates, line and paragraph separators, the BOM. A line break is one too: a value of 300 of them pushes the
// next argument out of the box.
final _unseen = RegExp(
  '[\u0000-\u001f\u007f-\u009f\u00ad\u061c\u180e\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]',
);

/// [text] with every character that is not what it looks like written as an escape (`\n`, `\t`, `\u202e`), so a value cannot
/// hide the arguments after it nor reorder what is read. [keepLines] leaves line breaks and tabs (a command), escaping the
/// rest.
String escapeUnseen(String text, {bool keepLines = false}) =>
    text.replaceAllMapped(_unseen, (m) {
      final c = m[0]!;
      if (c == '\n') return keepLines ? c : r'\n';
      if (c == '\t') return keepLines ? c : r'\t';
      if (c == '\r') return r'\r';
      return '\\u${c.codeUnitAt(0).toRadixString(16).padLeft(4, '0')}';
    });

/// A whole input as text, every argument of it: a command leads with the other arguments after it as `key: value` lines (an
/// object as JSON), any other input is its JSON, indented. No value can run into the next line or look like something else:
/// its line breaks and invisible or direction-changing characters are written as escapes.
String approvalFullText(Object? input) {
  final cmd = approvalCommandOf(input);
  if (cmd == null) {
    return escapeUnseen(const JsonEncoder.withIndent('  ').convert(input));
  }
  final rest = (input as Map).entries
      .where((e) => e.key != 'command')
      .map(
        (e) =>
            '${escapeUnseen('${e.key}')}: ${escapeUnseen(e.value is String ? e.value as String : jsonEncode(e.value))}',
      );
  return [escapeUnseen(cmd, keepLines: true), ...rest].join('\n');
}

/// A box of its own that scrolls past [maxHeight], with a line under it that says so while there is more below what is
/// visible: the arguments after the first screen are not out of sight for a person who does not know to scroll.
class ApprovalScrollBox extends StatefulWidget {
  const ApprovalScrollBox({
    super.key,
    required this.maxHeight,
    required this.child,
  });

  final double maxHeight;
  final Widget child;

  @override
  State<ApprovalScrollBox> createState() => _ApprovalScrollBoxState();
}

class _ApprovalScrollBoxState extends State<ApprovalScrollBox> {
  final _controller = ScrollController();
  bool _more = false;

  @override
  void initState() {
    super.initState();
    _controller.addListener(_measure);
    WidgetsBinding.instance.addPostFrameCallback((_) => _measure());
  }

  @override
  void didUpdateWidget(ApprovalScrollBox old) {
    super.didUpdateWidget(old);
    WidgetsBinding.instance.addPostFrameCallback((_) => _measure());
  }

  void _measure() {
    if (!mounted || !_controller.hasClients) return;
    final p = _controller.position;
    final more = p.maxScrollExtent - p.pixels > 1;
    if (more != _more) setState(() => _more = more);
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ConstrainedBox(
          constraints: BoxConstraints(maxHeight: widget.maxHeight),
          child: SingleChildScrollView(
            controller: _controller,
            child: widget.child,
          ),
        ),
        if (_more)
          Padding(
            padding: const EdgeInsets.only(top: Space.xs),
            child: Text(
              context.l10n.mobile_crew_approval_input_more,
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.muted),
            ),
          ),
      ],
    );
  }
}

/// "Wants to run" plus the tool name, with the shield.
class ApprovalToolLine extends StatelessWidget {
  const ApprovalToolLine({
    super.key,
    required this.approval,
    required this.weight,
    this.flexible = false,
  });

  final CrewmatePendingApproval? approval;
  final FontWeight weight;

  /// Wrap the text in a [Flexible] so a long tool name ellipsizes instead of overflowing.
  final bool flexible;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final tool = approval?.toolName;
    final text = Text(
      approvalTitle(l, tool, approval?.toolInput),
      style: Theme.of(context).textTheme.bodyMedium!
          .copyWith(color: c.warning, fontWeight: weight),
    );
    return Row(
      children: [
        Icon(Icons.shield_outlined, size: 14, color: c.warning),
        const SizedBox(width: Space.xs),
        if (flexible) Flexible(child: text) else text,
      ],
    );
  }
}

/// The command, monospaced on the ground colour.
class ApprovalCommandPreview extends StatelessWidget {
  const ApprovalCommandPreview(this.command, {super.key, this.maxHeight});
  final String command;

  /// A box of its own that scrolls past this height (a whole large input), so the answers stay in reach.
  final double? maxHeight;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final text = Text(
      command,
      style: Theme.of(context).textTheme.bodySmall!.copyWith(
        fontFamily: monoFamily,
        fontFamilyFallback: monoFallback,
        color: c.text,
      ),
    );
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.symmetric(
        horizontal: Space.md,
        vertical: Space.sm,
      ),
      decoration: BoxDecoration(
        color: c.ground,
        borderRadius: BorderRadius.circular(8),
      ),
      child: maxHeight == null
          ? text
          : ApprovalScrollBox(maxHeight: maxHeight!, child: text),
    );
  }
}

/// When a suspended call expires, in the phone's locale: the date and the time of day.
String approvalExpiry(BuildContext context, int unixSeconds) {
  final ml = MaterialLocalizations.of(context);
  final at = DateTime.fromMillisecondsSinceEpoch(unixSeconds * 1000);
  return '${ml.formatMediumDate(at)} ${ml.formatTimeOfDay(TimeOfDay.fromDateTime(at))}';
}

/// What did not hold, in the phone's language. A code this build does not know (a newer hostd) shows hostd's sentence.
String conditionDetail(AppLocalizations l, FailedCondition f) {
  final a = f.args;
  String s(String k) => '${a[k] ?? ''}';
  return switch (f.code) {
    'task_untrusted' => l.mobile_crew_approval_condition_task_untrusted,
    'merge_admin' => l.mobile_crew_approval_condition_merge_admin,
    'merge_auto' => l.mobile_crew_approval_condition_merge_auto,
    'merge_graphql' => l.mobile_crew_approval_condition_merge_graphql,
    'merge_unreadable' => l.mobile_crew_approval_condition_merge_unreadable,
    'pr_unreadable' => l.mobile_crew_approval_condition_pr_unreadable(
      s('reason'),
    ),
    'pr_no_head' => l.mobile_crew_approval_condition_pr_no_head,
    'pr_not_open' => l.mobile_crew_approval_condition_pr_not_open(s('state')),
    'pr_head_moved' => l.mobile_crew_approval_condition_pr_head_moved(
      s('said'),
      s('head'),
    ),
    'checks_not_green' => l.mobile_crew_approval_condition_checks_not_green(
      [for (final n in (a['failing'] as List? ?? const [])) '$n'].join(', '),
    ),
    'checks_pending' => l.mobile_crew_approval_condition_checks_pending,
    'review_self' => l.mobile_crew_approval_condition_review_self(
      s('crewmate'),
    ),
    'review_missing' => l.mobile_crew_approval_condition_review_missing(
      s('crewmate'),
    ),
    'review_by_author' => l.mobile_crew_approval_condition_review_by_author(
      s('crewmate'),
    ),
    'review_not_approved' =>
      l.mobile_crew_approval_condition_review_not_approved(s('crewmate')),
    'review_on_old_head' => l.mobile_crew_approval_condition_review_on_old_head(
      s('crewmate'),
      s('head'),
    ),
    'label_missing' => l.mobile_crew_approval_condition_label_missing(
      s('label'),
    ),
    'path_changed' => l.mobile_crew_approval_condition_path_changed(s('path')),
    'path_changed_more' => l.mobile_crew_approval_condition_path_changed_more(
      (a['count'] as num?)?.toInt() ?? 0,
    ),
    _ => f.why,
  };
}

/// The name and reason of the rule that held a call. hostd sends its own English: a rule it ships (`default.*`, a prefix
/// no owner's rule can take) is worded here by its id, a rule the owner wrote is shown as he wrote it.
(String, String?) ruleWords(
  AppLocalizations l,
  String id,
  String? label,
  String? reason,
) {
  // One rule per package runner (`default.pr-merge-bun`, ...), all with the words of the merge rule.
  final base = id.replaceFirst(RegExp(r'-(bun|npm|pnpm|yarn)$'), '');
  final shipped = switch (base) {
    'default.destructive' => (
      l.crew_rules_destructive_label,
      l.crew_rules_destructive_reason,
    ),
    'default.git-push-protected' => (
      l.crew_rules_git_push_protected_label,
      l.crew_rules_git_push_protected_reason,
    ),
    'default.pr-merge' => (
      l.crew_rules_pr_merge_label,
      l.crew_rules_pr_merge_reason,
    ),
    'default.pr-merge-unreadable' => (
      l.crew_rules_pr_merge_unreadable_label,
      l.crew_rules_pr_merge_unreadable_reason,
    ),
    'default.secret-stranger' => (
      l.crew_rules_secret_stranger_label,
      l.crew_rules_secret_stranger_reason,
    ),
    'default.stdin-interpreter' => (
      l.crew_rules_stdin_interpreter_label,
      l.crew_rules_stdin_interpreter_reason,
    ),
    'default.nested-engine' => (
      l.crew_rules_nested_engine_label,
      l.crew_rules_nested_engine_reason,
    ),
    _ => null,
  };
  if (shipped == null) return (label ?? id, reason);
  // A shipped reason is a clause that starts a line of its own here.
  final why = shipped.$2;
  return (shipped.$1, why[0].toUpperCase() + why.substring(1));
}

/// What else the owner should know about a held call: the policy rule that held it, and that it is a call a restart
/// interrupted, asked again. Nothing when it is neither.
class ApprovalHeldNotes extends StatelessWidget {
  const ApprovalHeldNotes(this.approval, {super.key});
  final CrewmatePendingApproval approval;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final rule = approval.ruleId == null
        ? null
        : ruleWords(
            l,
            approval.ruleId!,
            approval.ruleLabel,
            approval.ruleReason,
          );
    final notes = [
      if (rule != null) l.mobile_crew_approval_held_by_rule(rule.$1),
      ?rule?.$2,
      for (final f in approval.failedConditions)
        l.mobile_crew_approval_condition_failed(
          f.condition,
          conditionDetail(l, f),
        ),
      if (approval.reaskedAfterRestart) l.mobile_crew_approval_reasked,
      if (approval.suspended)
        l.mobile_crew_approval_suspended(
          approval.expiresAt == null
              ? '-'
              : approvalExpiry(context, approval.expiresAt!),
        ),
    ];
    if (notes.isEmpty) return const SizedBox.shrink();
    return Padding(
      padding: const EdgeInsets.only(top: Space.sm),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          for (final n in notes)
            Text(
              n,
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.muted, height: 1.35),
            ),
        ],
      ),
    );
  }
}

/// Why a mode did not decide this call, when a rail held it: protected paths and tasks that never auto-run ask in
/// every mode, and can only be allowed once.
class ApprovalRailNote extends StatelessWidget {
  const ApprovalRailNote(this.rail, {super.key});
  final ApprovalRail rail;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Icon(Icons.gpp_maybe_outlined, size: 14, color: c.muted),
        const SizedBox(width: Space.xs),
        Expanded(
          child: Text(
            switch (rail) {
              ApprovalRail.protectedPath =>
                l.mobile_crew_approval_rail_protected_path,
              ApprovalRail.noAuto => l.mobile_crew_approval_rail_no_auto,
            },
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted, height: 1.35),
          ),
        ),
      ],
    );
  }
}
