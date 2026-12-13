/// The pieces every "this crewmate wants to run a tool" surface shares (the chat bubble and
/// the Crew tab's needs-you card): the tool line, the command preview and the rail note. The answer buttons are
/// `permissions/approval_actions.dart`.
library;

import 'dart:convert';

import 'package:material_ui/material_ui.dart';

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
          : ApprovalCommandPreview(approvalFullText(toolInput), maxHeight: 240);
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
        if (input.loaded)
          ApprovalCommandPreview(approvalFullText(input.full), maxHeight: 240)
        else if (failed) ...[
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

/// A whole input as text, every argument of it: a command leads with the other arguments after it as `key: value` lines (an
/// object as JSON), any other input is its JSON, indented.
String approvalFullText(Object? input) {
  final cmd = approvalCommandOf(input);
  if (cmd == null) return const JsonEncoder.withIndent('  ').convert(input);
  final rest = (input as Map).entries
      .where((e) => e.key != 'command')
      .map(
        (e) => '${e.key}: ${e.value is String ? e.value : jsonEncode(e.value)}',
      );
  return [cmd, ...rest].join('\n');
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
      tool == null
          ? l.mobile_crew_approval_wants_to_run_unknown
          : l.mobile_crew_approval_wants_to_run(tool),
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
          : ConstrainedBox(
              constraints: BoxConstraints(maxHeight: maxHeight!),
              child: SingleChildScrollView(child: text),
            ),
    );
  }
}

/// When a suspended call expires, in the phone's locale: the date and the time of day.
String approvalExpiry(BuildContext context, int unixSeconds) {
  final ml = MaterialLocalizations.of(context);
  final at = DateTime.fromMillisecondsSinceEpoch(unixSeconds * 1000);
  return '${ml.formatMediumDate(at)} ${ml.formatTimeOfDay(TimeOfDay.fromDateTime(at))}';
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
    final notes = [
      if (approval.ruleId != null)
        l.mobile_crew_approval_held_by_rule(approval.ruleId!),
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
