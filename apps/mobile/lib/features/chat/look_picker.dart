/// Choosing a face: a colour, eyes and a hat, each shown as it will look.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_avatar.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';

class LookPicker extends StatelessWidget {
  const LookPicker({
    super.key,
    required this.seed,
    required this.look,
    required this.onChanged,
  });
  final String seed;

  /// Null while none was chosen.
  final Map<String, dynamic>? look;
  final void Function(Map<String, dynamic> look) onChanged;

  static String _hex(Color c) =>
      '#${(c.toARGB32() & 0xFFFFFF).toRadixString(16).padLeft(6, '0')}';

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final now = CrewLook.from(look, seed);
    Map<String, dynamic> base() => {
      ...?look,
      'color': _hex(now.color),
      'eyes': now.eyes,
      'hat': now.hat,
    };
    Widget row(List<Widget> children) => SizedBox(
      height: 52,
      child: ListView(scrollDirection: Axis.horizontal, children: children),
    );
    Widget choice(
      String label,
      bool picked,
      String key,
      String value,
      Widget face,
    ) => Semantics(
      button: true,
      selected: picked,
      label: label,
      excludeSemantics: true,
      child: InkWell(
        key: ValueKey('look-$key-$value'),
        borderRadius: BorderRadius.circular(Space.radiusSm),
        onTap: () => onChanged({...base(), key: value}),
        child: Container(
          width: 52,
          alignment: Alignment.center,
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(Space.radiusSm),
            border: Border.all(
              color: picked ? c.accent : Colors.transparent,
              width: 2,
            ),
          ),
          child: face,
        ),
      ),
    );
    Widget face(String key, String value) => Crewmate(
      seed: seed,
      look: {...base(), key: value},
      state: CrewState.idle,
      size: 40,
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        row([
          for (final (i, color) in crewColors.indexed)
            choice(
              l.mobile_chat_look_color(i + 1),
              now.color == color,
              'color',
              _hex(color),
              CircleAvatar(backgroundColor: color, radius: 14),
            ),
        ]),
        row([
          for (final (i, eyes) in crewEyes.indexed)
            choice(
              l.mobile_chat_look_eyes(i + 1),
              now.eyes == eyes,
              'eyes',
              eyes,
              face('eyes', eyes),
            ),
        ]),
        row([
          for (final (i, hat) in crewHats.indexed)
            choice(
              l.mobile_chat_look_hat(i + 1),
              now.hat == hat,
              'hat',
              hat,
              face('hat', hat),
            ),
        ]),
      ],
    );
  }
}
