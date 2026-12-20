/// Dynamic Type at the sizes where a row of icon, text and chips no longer fits side by side.
library;

import 'package:material_ui/material_ui.dart';

/// Whether the phone's text is scaled past what a horizontal row holds: the parts of that row go one under the other
/// (a name under its chips, a button under its line), or each word of the text gets a line of its own.
bool isLargeText(BuildContext context) =>
    MediaQuery.textScalerOf(context).scale(16) / 16 > 1.3;
