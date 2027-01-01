import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/l10n.dart';

/// Asks for one line of text; `null` when dismissed.
Future<String?> askText(
  BuildContext context,
  String label, {
  String initial = '',
}) => showDialog<String>(
  context: context,
  builder: (_) => AskDialog(label, initial: initial),
);

/// A one-field prompt; it owns its controller so the dialog's exit animation never
/// paints a disposed one.
class AskDialog extends StatefulWidget {
  const AskDialog(this.label, {super.key, this.initial = ''});
  final String label;
  final String initial;

  @override
  State<AskDialog> createState() => _AskDialogState();
}

class _AskDialogState extends State<AskDialog> {
  late final _ctl = TextEditingController(text: widget.initial);

  @override
  void dispose() {
    _ctl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text(widget.label),
    content: TextField(
      controller: _ctl,
      autofocus: true,
      minLines: 1,
      maxLines: 4,
      textCapitalization: TextCapitalization.sentences,
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.pop(context),
        child: Text(context.l10n.common_action_cancel),
      ),
      FilledButton(
        onPressed: () => Navigator.pop(context, _ctl.text.trim()),
        child: Text(context.l10n.mobile_crew_chat_composer_send),
      ),
    ],
  );
}
