import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';

import 'package:atlas_mobile/core/ui/l10n.dart';

/// Copies [text] on long-press, with a haptic tick and a short confirmation.
Future<void> copyText(BuildContext context, String text) async {
  HapticFeedback.selectionClick();
  await Clipboard.setData(ClipboardData(text: text));
  if (!context.mounted) return;
  ScaffoldMessenger.of(context)
    ..hideCurrentSnackBar()
    ..showSnackBar(
      SnackBar(
        content: Text(context.l10n.mobile_crew_invite_copied),
        duration: Duration(milliseconds: 1200),
      ),
    );
}
