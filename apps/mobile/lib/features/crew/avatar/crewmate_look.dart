/// What a crewmate looks like and how it feels: the `look` (colour, eyes, hat) from `crewmate_list`,
/// the colour helpers ported from the desktop's `look.ts`, and the presence state the face shows.
library;

import 'package:flutter/foundation.dart' show mapEquals;
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

const crewColors = [
  Color(0xFF3D5BFF),
  Color(0xFF38BDF8),
  Color(0xFF8B5CF6),
  Color(0xFFEC4899),
  Color(0xFFF43F5E),
  Color(0xFFF97316),
  Color(0xFFEAB308),
  Color(0xFF22C55E),
  Color(0xFF14B8A6),
];

/// The eyes and hats the phone draws.
const crewEyes = {'round', 'dots', 'happy', 'visor', 'cyclops', 'sleepy'};
const crewHats = {
  'none',
  'straw',
  'cap',
  'beanie',
  'tophat',
  'crown',
  'party',
  'wizard',
  'headphones',
  'antenna',
  'bicorne',
  'bandana',
  'kerchief',
};

/// The faces the phone draws: the duck bills, which replace the mouth. Eyewear is desktop-only, so it reads as none here.
const _faces = {'none', 'duckbill', 'duckbill-scar'};

/// look.ts `PAINT_SLOTS`: the colours a person can set apart from the body. The phone draws the hat, the bill (the duck
/// faces), the pupils and the cheeks; the outfit and tool slots are kept so a look round-trips, but never drawn here.
const paintSlots = {
  'hat',
  'hat_accent',
  'outfit',
  'outfit_accent',
  'tool',
  'tool_accent',
  'face',
  'face_accent',
  'eyes',
  'cheeks',
};

/// look.ts `PIECE_PAINT` for the pieces the phone draws: each one's own main and accent colour, what it is drawn in until
/// painted. `body` is the crewmate's colour, `glow` its light tint (`shade(color, 0.55)`).
const _hatPaint = <String, (String, String)>{
  'straw': ('#e8c36a', 'body'), // straw, band
  'cap': ('#ef4444', '#b91c1c'), // crown, brim and button
  'beanie': ('#f59e0b', '#fde68a'), // knit, pom
  'tophat': ('#18181b', '#dc2626'), // hat, band
  'crown': ('#facc15', '#ef4444'), // gold, gems
  'party': ('#ec4899', '#fde047'), // cone, stripes
  'wizard': ('#6d28d9', '#fde047'), // hat, star
  'headphones': ('#3f3f46', 'glow'), // cups and band, lights
  'antenna': ('#3f3f46', 'glow'), // stalk, beacon
  'bicorne': ('#f1e4c2', 'body'), // chart paper, band and cockade
  'bandana': ('body', '#ffffff'), // cloth, dots
  'kerchief': ('#1d1d24', '#3fa34d'), // cloth, hair
};
const _facePaint = <String, (String, String)>{
  'duckbill': ('#ffa41b', '#7a1f2b'), // bill, inside of the mouth
  'duckbill-scar': ('#ffa41b', '#14142b'), // bill, scar
};

/// look.ts `EYE_INK` and `CHEEK`: the pupils' and cheeks' own colours.
const eyeInk = Color(0xFF14142B);
const cheekPink = Color(0xFFFF7AA8);

final _hex = RegExp(r'^#[0-9a-fA-F]{6}$');
Color? _parseHex(Object? v) => v is String && _hex.hasMatch(v)
    ? Color(0xFF000000 | int.parse(v.substring(1), radix: 16))
    : null;

/// A piece's drawn main and accent colour, and whether each was painted (a painted colour derives its other tones with
/// [shade]; an unpainted one keeps the piece's own, exactly as before paint existed).
class PiecePaint {
  const PiecePaint(
    this.main,
    this.accent, {
    required this.mainPainted,
    required this.accentPainted,
  });
  final Color main, accent;
  final bool mainPainted, accentPainted;

  /// A tone of the main colour: `original` unpainted, else the painted colour shaded by [amount].
  Color fromMain(Color original, double amount) =>
      mainPainted ? shade(main, amount) : original;
}

/// look.ts `resolvePaint` for what the phone draws: the hat's and the bill's colours (`null` when the crewmate wears no
/// hat or no bill), the pupils' ink and the cheeks' colour.
class CrewPaint {
  const CrewPaint({
    this.hat,
    this.face,
    required this.eyes,
    required this.cheeks,
  });
  final PiecePaint? hat, face;
  final Color eyes, cheeks;
}

/// What a crewmate looks like. Built from the untrusted `look` of `crewmate_list`.
class CrewLook {
  const CrewLook({
    required this.color,
    required this.eyes,
    required this.hat,
    this.face = 'none',
    this.paint = const {},
  });
  final Color color;
  final String eyes;
  final String hat;
  final String face;

  /// Colours changed from the pieces' own, by slot; empty: every piece in its own colours.
  final Map<String, Color> paint;

  @override
  bool operator ==(Object other) =>
      other is CrewLook &&
      other.color == color &&
      other.eyes == eyes &&
      other.hat == hat &&
      other.face == face &&
      mapEquals(other.paint, paint);

  @override
  int get hashCode => Object.hash(color, eyes, hat, face, paint.length);

  /// look.ts `resolvePaint`, for the slots the phone draws.
  CrewPaint resolvePaint() {
    Color swatch(String s) => switch (s) {
      'body' => color,
      'glow' => shade(color, 0.55),
      _ => _parseHex(s)!,
    };
    PiecePaint? piece(String slot, (String, String)? defaults) =>
        defaults == null
        ? null
        : PiecePaint(
            paint[slot] ?? swatch(defaults.$1),
            paint['${slot}_accent'] ?? swatch(defaults.$2),
            mainPainted: paint.containsKey(slot),
            accentPainted: paint.containsKey('${slot}_accent'),
          );
    return CrewPaint(
      hat: piece('hat', _hatPaint[hat]),
      face: piece('face', _facePaint[face]),
      eyes: paint['eyes'] ?? eyeInk,
      cheeks: paint['cheeks'] ?? cheekPink,
    );
  }

  /// look.ts `isBill`: the face replaces the crewmate's mouth.
  bool get bill => face == 'duckbill' || face == 'duckbill-scar';

  /// look.ts `hash`: the same seed picks the same colour as on the desktop.
  static int _hash(String seed) {
    var h = 0;
    for (final u in seed.codeUnits) {
      h = (h * 31 + u) & 0xFFFFFFFF;
    }
    return h;
  }

  /// look.ts `normalizeLook`: every valid field is kept, each invalid one falls back to the
  /// seed's default (a bad hat must not reset the colour).
  factory CrewLook.from(Map<String, dynamic>? raw, String seed) {
    final fallback = crewColors[_hash(seed) % crewColors.length];
    final color = _parseHex(raw?['color']) ?? fallback;
    final eyes = raw?['eyes'];
    final hat = raw?['hat'];
    final face = raw?['face'];
    final rawPaint = raw?['paint'];
    final paint = <String, Color>{};
    if (rawPaint is Map) {
      for (final slot in paintSlots) {
        final c = _parseHex(rawPaint[slot]);
        if (c != null) paint[slot] = c;
      }
    }
    return CrewLook(
      color: color,
      eyes: crewEyes.contains(eyes) ? eyes as String : 'round',
      hat: crewHats.contains(hat) ? hat as String : 'straw',
      face: _faces.contains(face) ? face as String : 'none',
      paint: paint,
    );
  }
}

/// look.ts `shade`: toward white (amount > 0) or black (amount < 0).
Color shade(Color c, double amount) {
  final a = amount.clamp(-1.0, 1.0);
  final t = a > 0 ? 1.0 : 0.0;
  double mix(double v) => v + (t - v) * a.abs();
  return Color.from(alpha: 1, red: mix(c.r), green: mix(c.g), blue: mix(c.b));
}

/// A crewmate's presence, as the face shows it.
enum CrewState {
  idle,
  working,
  needsYou,
  offline;

  static CrewState of(String state, {bool online = true}) {
    if (!online) return CrewState.offline;
    return switch (state) {
      'working' => CrewState.working,
      'needs_you' => CrewState.needsYou,
      _ => CrewState.idle,
    };
  }

  /// How the state reads as a label of its own, in sentence case ("On deck" is idle).
  String wordIn(AppLocalizations l) => switch (this) {
    CrewState.working => l.mobile_agents_agent_info_working,
    CrewState.needsYou => l.mobile_crew_run_needs_you,
    CrewState.offline => l.mobile_crew_avatar_crewmate_look_offline,
    CrewState.idle => l.mobile_crew_avatar_crewmate_look_deck,
  };

  /// The state's colour in the UI.
  Color color(AtlasColors c) => switch (this) {
    CrewState.working => c.accent,
    CrewState.needsYou => c.warning,
    CrewState.offline => c.muted,
    CrewState.idle => c.success,
  };

  /// Working and needs-you pulse; the others sit still.
  bool get pulses => this == CrewState.working || this == CrewState.needsYou;
}
