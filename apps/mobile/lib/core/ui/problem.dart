import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/explained.dart';
import 'package:atlas_mobile/core/protocol/host_refusal_text.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

import 'atlas_theme.dart';

/// What went wrong, said for a person: a title, one plain sentence, the steps that fix it, and the raw
/// text only under "Details". Every error state in the app is built from one of these ([Problem.of]), so
/// the same failure always reads the same way.
class Problem {
  const Problem({
    required this.title,
    required this.message,
    this.steps = const [],
    this.reason,
    this.details,
    this.icon = Icons.error_outline_rounded,
    this.tone = ProblemTone.error,
  });

  final String title;
  final String message;

  /// What to do, in order. Text in backticks is shown as a command.
  final List<String> steps;

  /// The sender's own short reason, shown under [message]: what is wrong with what the person typed or did.
  final String? reason;

  /// The raw error, for "Details" (copyable). Null when there is nothing more than [message].
  final String? details;
  final IconData icon;
  final ProblemTone tone;

  /// The problem behind [error], seen while doing [doing] ("read your inbox"), on [computer] when known.
  factory Problem.of(
    AppLocalizations l,
    Object error, {
    required String doing,
    String? computer,
  }) {
    final where = computer ?? l.mobile_ui_computer_state_computer;
    final raw = errorText(error);
    if (error is DeviceOffline) return Problem._offline(l, where);
    if (error is DeviceProtocolMismatch) {
      return Problem(
        icon: Icons.system_update_alt_rounded,
        tone: ProblemTone.warning,
        title: error.mismatch.title,
        message: error.mismatch.message,
      );
    }
    // The app's own words: a String it threw, why there is no connection, or "the computer refused" for a reply
    // that gave no reason. [Explained] is one of them, with its sender's words for "Details".
    if (error is String ||
        error is DeviceUnavailable ||
        error is Explained ||
        _appWords(l, raw)) {
      return Problem(
        title: l.mobile_problem_couldn_t(doing),
        message: _appWords(l, raw)
            ? raw[0].toUpperCase() + raw.substring(1)
            : raw,
        steps: _appWords(l, raw) ? [l.mobile_problem_step_try_again] : const [],
        details: error is Explained ? error.details : null,
      );
    }
    final unknown = RegExp(r'unknown variant `([a-z_]+)`').firstMatch(raw);
    if (unknown != null) {
      return Problem(
        icon: Icons.system_update_alt_rounded,
        tone: ProblemTone.warning,
        title: l.mobile_problem_atlas_out_date(where),
        message: l.mobile_problem_app_asked_something_atlas(unknown.group(1)!),
        steps: [
          l.mobile_problem_step_update_atlas(where),
          l.mobile_problem_come_back_here_tap,
        ],
        details: raw,
      );
    }
    // hostd's own refusal, by its code: said in words, with who can fix it (never its code or English text).
    if (error is HostRefusal &&
        (error.code != null || isPermissionRefusal(error))) {
      // A lock only for what permission refuses; a session that cannot be read is a failure.
      final session = '${error.code}'.startsWith('agent.');
      return Problem(
        icon: session
            ? Icons.error_outline_rounded
            : Icons.lock_outline_rounded,
        title: isPermissionRefusal(error)
            ? l.mobile_problem_phone_isn_t_allowed
            : l.mobile_problem_couldn_t(doing),
        message: hostRefusalText(l, error, where: where),
        details: error.text,
      );
    }
    final lower = raw.toLowerCase();
    if (lower.contains('timed out') || lower.contains('timeout')) {
      return Problem(
        icon: Icons.hourglass_bottom_rounded,
        tone: ProblemTone.warning,
        title: l.mobile_problem_took_too_long_answer(where),
        message: l.mobile_problem_request_didn_t_come(doing),
        steps: [
          l.mobile_problem_step_slow_connection,
          l.mobile_problem_if_keeps_happening_check(where),
        ],
        details: raw,
      );
    }
    if (lower.contains('not allowed') ||
        lower.contains('forbidden') ||
        lower.contains('scope')) {
      return Problem(
        icon: Icons.lock_outline_rounded,
        title: l.mobile_problem_phone_isn_t_allowed,
        message: l.mobile_problem_refused_let_phone(where, doing),
        steps: [
          l.mobile_problem_step_open_settings(where),
          l.mobile_problem_give_phone_permission_needs,
        ],
        details: raw,
      );
    }
    return Problem._uncoded(l, raw, doing);
  }

  /// A failure in its sender's own words (the computer, the system, a library) and no code: a sentence of ours,
  /// and those words shown under it when they are a short reason a person can read, else under "Details".
  factory Problem._uncoded(AppLocalizations l, String raw, String doing) {
    final blank = raw.trim().isEmpty;
    final technical = !blank && _technical(raw);
    return Problem(
      title: l.mobile_problem_couldn_t(doing),
      message: blank
          ? l.mobile_problem_something_went_wrong
          : technical
          ? l.mobile_problem_no_words
          : l.mobile_problem_did_not_work,
      steps: [l.mobile_problem_step_try_again],
      reason: blank || technical ? null : raw,
      details: technical ? raw : null,
    );
  }

  factory Problem._offline(AppLocalizations l, String where) => Problem(
    icon: Icons.wifi_off_rounded,
    tone: ProblemTone.warning,
    title: l.mobile_problem_can_t_reach(where),
    message: l.mobile_problem_phone_could_not_open,
    steps: [
      l.mobile_problem_step_check_awake(where),
      l.mobile_problem_open_atlas_desktop_there,
      l.mobile_problem_phone_needs_internet_same,
    ],
  );

  /// [error] for a snack bar or an inline note, which have no title and no action of their own to name.
  /// An unreachable or outdated computer is said by its name here: there is no title to carry it.
  factory Problem.brief(AppLocalizations l, Object error, {String? computer}) {
    final p = Problem.of(
      l,
      error,
      doing: l.mobile_problem_do_that,
      computer: computer,
    );
    return error is DeviceOffline
        ? Problem(title: p.title, message: error.message)
        : p;
  }
}

/// Whether [raw] is for whoever has to fix it, not for the person reading: long, or with a path, an identifier
/// or a library's own wrapping.
bool _technical(String raw) =>
    raw.length > 160 || raw.contains('\n') || _jargon.hasMatch(raw);

final _jargon = RegExp(
  r'Exception|Error\b|^Bad state|^(fatal|error|panic)\b|errno|os error|'
  r'[{}<>\[\]`]|::|\b[a-z]+_[a-z_]+\b|(^|\s)[.~]?[\w.-]*/[\w./-]+',
);

/// Whether [raw] is a sentence the app wrote itself for a call that got no reply or no reason.
bool _appWords(AppLocalizations l, String raw) =>
    raw == l.mobile_app_computer_refused ||
    raw == l.mobile_app_server_refused ||
    raw == l.mobile_app_connection_closed ||
    RegExp(
      '^${RegExp.escape(l.mobile_app_did_not_answer(-1)).replaceFirst('-1', r'\d+')}\$',
    ).hasMatch(raw);

/// [wrap] around the sentence for [error] ("Couldn't save: {why}"), keeping its raw words for "Details".
Explained explained(
  AppLocalizations l,
  Object error,
  String Function(String why) wrap, {
  String? computer,
}) {
  final p = Problem.brief(l, error, computer: computer);
  final raw = errorText(error);
  final why = p.reason ?? (_appWords(l, raw) ? raw : p.message);
  return Explained(wrap(why), p.details);
}

/// A failure in one place of a screen or a snack bar: its sentence, and the raw text behind "Details".
class ProblemLine extends StatefulWidget {
  const ProblemLine(
    this.error, {
    super.key,
    this.computer,
    this.style,
    this.textAlign,
  });

  final Object error;
  final String? computer;
  final TextStyle? style;
  final TextAlign? textAlign;

  @override
  State<ProblemLine> createState() => _ProblemLineState();
}

class _ProblemLineState extends State<ProblemLine> {
  bool _open = false;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final p = Problem.brief(l, widget.error, computer: widget.computer);
    final style = widget.style ?? DefaultTextStyle.of(context).style;
    final said = Text(p.message, textAlign: widget.textAlign, style: style);
    // With nothing more to show it lays out exactly as the text alone.
    if (p.details == null && p.reason == null) return said;
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: switch (widget.textAlign) {
        TextAlign.end => CrossAxisAlignment.end,
        TextAlign.center => CrossAxisAlignment.center,
        _ => CrossAxisAlignment.start,
      },
      children: [
        said,
        if (p.reason != null)
          Text(p.reason!, textAlign: widget.textAlign, style: style),
        if (p.details != null)
          InkWell(
            onTap: () => setState(() => _open = !_open),
            child: Padding(
              padding: const EdgeInsets.symmetric(vertical: Space.sm),
              child: Text(
                _open ? l.mobile_problem_hide_details : l.common_details,
                style: style.copyWith(
                  fontWeight: FontWeight.w700,
                  decoration: TextDecoration.underline,
                ),
              ),
            ),
          ),
        if (_open)
          SelectableText(
            p.details!,
            style: style.copyWith(
              fontFamily: monoFamily,
              fontFamilyFallback: monoFallback,
            ),
          ),
      ],
    );
  }
}

/// A snack bar saying [error]: longer than the usual one when it may have "Details" to reach.
SnackBar problemSnackBar(Object error, {String? computer}) => SnackBar(
  duration: Duration(seconds: error is String ? 4 : 8),
  content: ProblemLine(error, computer: computer),
);

enum ProblemTone { error, warning }

/// A [Problem] as a full state: tinted icon, title, sentence, numbered steps, actions, collapsible details.
class ProblemView extends StatefulWidget {
  const ProblemView({
    super.key,
    required this.problem,
    this.onRetry,
    this.action,
  });

  final Problem problem;
  final VoidCallback? onRetry;

  /// Replaces "Try again" when the fix is elsewhere.
  final Widget? action;

  @override
  State<ProblemView> createState() => _ProblemViewState();
}

class _ProblemViewState extends State<ProblemView> {
  bool _open = false;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final p = widget.problem;
    final tone = p.tone == ProblemTone.warning ? c.warning : c.error;
    final t = Theme.of(context).textTheme;
    return LayoutBuilder(
      builder: (context, box) => SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(Space.xl, Space.xl, Space.xl, 140),
        child: ConstrainedBox(
          constraints: BoxConstraints(minHeight: box.maxHeight - 160),
          child: Column(
            mainAxisAlignment: MainAxisAlignment.center,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Container(
                width: 52,
                height: 52,
                decoration: BoxDecoration(
                  color: tone.withValues(alpha: .12),
                  borderRadius: BorderRadius.circular(16),
                  border: Border.all(color: tone.withValues(alpha: .28)),
                ),
                child: Icon(p.icon, color: tone, size: 26),
              ),
              const SizedBox(height: Space.lg),
              Text(p.title, style: t.titleLarge),
              const SizedBox(height: Space.sm),
              Text(
                p.message,
                style: t.bodyLarge!.copyWith(color: c.muted, height: 1.45),
              ),
              if (p.reason != null) ...[
                const SizedBox(height: Space.xs),
                Text(
                  p.reason![0].toUpperCase() + p.reason!.substring(1),
                  style: t.bodyLarge!.copyWith(color: c.text),
                ),
              ],
              if (p.steps.isNotEmpty) ...[
                const SizedBox(height: Space.lg),
                Container(
                  width: double.infinity,
                  padding: const EdgeInsets.all(Space.md),
                  decoration: BoxDecoration(
                    color: c.base,
                    borderRadius: BorderRadius.circular(Space.radius),
                    border: Border.all(color: c.borderSubtle),
                  ),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      for (var i = 0; i < p.steps.length; i++)
                        Padding(
                          padding: EdgeInsets.only(
                            bottom: i == p.steps.length - 1 ? 0 : Space.md,
                          ),
                          child: Row(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Container(
                                width: 22,
                                height: 22,
                                alignment: Alignment.center,
                                decoration: BoxDecoration(
                                  color: c.raised,
                                  shape: BoxShape.circle,
                                ),
                                child: Text(
                                  '${i + 1}',
                                  style: t.labelSmall!.copyWith(
                                    color: c.text,
                                    fontWeight: FontWeight.w700,
                                  ),
                                ),
                              ),
                              const SizedBox(width: Space.md),
                              Expanded(child: _StepText(p.steps[i])),
                            ],
                          ),
                        ),
                    ],
                  ),
                ),
              ],
              const SizedBox(height: Space.lg),
              // Wraps: a long action label next to Details does not fit a 320 pt phone in one line.
              Wrap(
                spacing: Space.sm,
                runSpacing: Space.sm,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  ?widget.action ??
                      (widget.onRetry == null
                          ? null
                          : FilledButton.icon(
                              onPressed: widget.onRetry,
                              icon: const Icon(Icons.refresh_rounded, size: 18),
                              label: Text(context.l10n.mobile_crew_run_retry),
                            )),
                  if (p.details != null)
                    TextButton(
                      onPressed: () => setState(() => _open = !_open),
                      child: Text(
                        _open
                            ? context.l10n.mobile_problem_hide_details
                            : context.l10n.common_details,
                      ),
                    ),
                ],
              ),
              if (p.details != null && _open) ...[
                const SizedBox(height: Space.sm),
                GestureDetector(
                  onLongPress: () {
                    Clipboard.setData(ClipboardData(text: p.details!));
                    ScaffoldMessenger.maybeOf(context)?.showSnackBar(
                      SnackBar(
                        content: Text(
                          context.l10n.mobile_problem_details_copied,
                        ),
                      ),
                    );
                  },
                  child: Container(
                    width: double.infinity,
                    padding: const EdgeInsets.all(Space.md),
                    decoration: BoxDecoration(
                      color: c.ground,
                      borderRadius: BorderRadius.circular(Space.radiusSm),
                      border: Border.all(color: c.borderSubtle),
                    ),
                    child: SelectableText(
                      p.details!,
                      style: t.bodySmall!.copyWith(
                        fontFamily: 'Menlo',
                        color: c.muted,
                        height: 1.4,
                      ),
                    ),
                  ),
                ),
                const SizedBox(height: Space.xs),
                Text(
                  context.l10n.mobile_problem_long_press_copy,
                  style: t.labelSmall,
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

/// A step with `backtick` spans drawn as commands.
class _StepText extends StatelessWidget {
  const _StepText(this.text);
  final String text;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final base = Theme.of(context).textTheme.bodyMedium!
        .copyWith(color: c.text, height: 1.45);
    final parts = text.split('`');
    return Text.rich(
      TextSpan(
        style: base,
        children: [
          for (var i = 0; i < parts.length; i++)
            i.isOdd
                ? WidgetSpan(
                    alignment: PlaceholderAlignment.middle,
                    child: Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 6,
                        vertical: 1,
                      ),
                      decoration: BoxDecoration(
                        color: c.raised,
                        borderRadius: BorderRadius.circular(5),
                      ),
                      child: Text(
                        parts[i],
                        style: base.copyWith(
                          fontFamily: 'Menlo',
                          fontSize: TextSize.small,
                          color: c.accent,
                        ),
                      ),
                    ),
                  )
                : TextSpan(text: parts[i]),
        ],
      ),
    );
  }
}
