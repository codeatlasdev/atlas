import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';

/// [literal] as an argument of a translated message that draws it as code: [CodeText] splits on the backticks.
/// The words a person types into a rule (`success`, `deploy.yml`) are passed this way, so a translator never
/// sees them as prose and they stay as GitHub spells them.
String codeLiteral(String literal) => '`$literal`';

/// A sentence whose `backtick` spans are drawn in the mono face, in line with the words around them (so a long
/// one wraps like text and follows the text size).
class CodeText extends StatelessWidget {
  const CodeText(this.text, {super.key, required this.style});

  final String text;
  final TextStyle style;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final parts = text.split('`');
    return Text.rich(
      TextSpan(
        style: style,
        children: [
          for (var i = 0; i < parts.length; i++)
            if (parts[i].isNotEmpty)
              TextSpan(
                text: parts[i],
                style: i.isOdd
                    ? style.copyWith(
                        fontFamily: monoFamily,
                        fontFamilyFallback: monoFallback,
                        color: c.text,
                      )
                    : null,
              ),
        ],
      ),
    );
  }
}
