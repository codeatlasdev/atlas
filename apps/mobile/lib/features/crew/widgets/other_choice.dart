/// The last option of every conversational choice card, added by the app and never by the agent: "Other…" opens a
/// field for the owner's own answer. Opening it sends nothing; the text goes out on Send or the keyboard's action,
/// only when it has something in it, and Escape (a hardware keyboard) closes the field and returns to the button.
/// Not for permission or decision cards.
library;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/chat/crewmate_card_frame.dart';
import 'package:atlas_mobile/features/crew/widgets/pill_buttons.dart';

class OtherChoice extends StatefulWidget {
  const OtherChoice({
    super.key,
    required this.onSubmit,
    this.letter,
    this.busy = false,
  });

  /// Called with the trimmed, non-empty text.
  final ValueChanged<String> onSubmit;

  /// The badge of this option (the letter after the agent's last one), when the card letters its options.
  final String? letter;

  /// An answer is in flight: nothing can be opened or sent.
  final bool busy;

  @override
  State<OtherChoice> createState() => _OtherChoiceState();
}

class _OtherChoiceState extends State<OtherChoice> {
  final _controller = TextEditingController();
  final _toggle = FocusNode();
  bool _open = false;

  @override
  void dispose() {
    _controller.dispose();
    _toggle.dispose();
    super.dispose();
  }

  void _show() => setState(() {
    _open = !_open;
    _controller.clear();
  });

  void _close() {
    setState(() {
      _open = false;
      _controller.clear();
    });
    _toggle.requestFocus();
  }

  void _send() {
    final v = _controller.text.trim();
    if (v.isNotEmpty && !widget.busy) widget.onSubmit(v);
  }

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        OutlinedButton(
          focusNode: _toggle,
          onPressed: widget.busy ? null : _show,
          style: OutlinedButton.styleFrom(
            foregroundColor: c.text,
            side: BorderSide(color: c.borderSubtle),
            padding: const EdgeInsets.symmetric(
              horizontal: Space.md,
              vertical: Space.sm,
            ),
            minimumSize: const Size(double.infinity, 48),
            tapTargetSize: MaterialTapTargetSize.padded,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(10),
            ),
            alignment: Alignment.centerLeft,
          ),
          child: Row(
            children: [
              if (widget.letter != null) ...[
                Container(
                  width: 22,
                  height: 22,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    color: c.ground,
                    borderRadius: BorderRadius.circular(4),
                    border: Border.all(color: c.borderSubtle),
                  ),
                  child: Text(
                    widget.letter!,
                    style: Theme.of(context).textTheme.labelSmall!
                        .copyWith(fontWeight: FontWeight.w600, color: c.muted),
                  ),
                ),
                const SizedBox(width: Space.md),
              ],
              Flexible(
                child: Text(
                  context.l10n.mobile_crew_choice_other,
                  style: Theme.of(context).textTheme.bodyLarge!
                      .copyWith(color: c.text),
                ),
              ),
            ],
          ),
        ),
        if (_open) ...[
          const SizedBox(height: Space.sm),
          CallbackShortcuts(
            bindings: {
              const SingleActivator(LogicalKeyboardKey.escape): _close,
            },
            child: AnswerField(
              controller: _controller,
              hint: context.l10n.mobile_crew_choice_other_hint,
              autofocus: true,
              onSubmitted: (_) => _send(),
            ),
          ),
          const SizedBox(height: Space.sm),
          ListenableBuilder(
            listenable: _controller,
            builder: (context, _) => WarnPillButton(
              label: context.l10n.mobile_crew_choice_send,
              onPressed: widget.busy || _controller.text.trim().isEmpty
                  ? null
                  : _send,
            ),
          ),
        ],
      ],
    );
  }
}
