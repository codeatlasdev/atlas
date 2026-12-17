// The look of a crewmate arrives untrusted in `crewmate_list`; its `paint` (the colours a person set apart from the
// pieces' own) is read exactly like the desktop's `normalizeLook`: known slots with a `#rrggbb`, the rest dropped.
import 'package:flutter/painting.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';

Color hex(int rgb) => Color(0xFF000000 | rgb);

void main() {
  group('CrewLook.from paint', () {
    test('keeps known slots with a valid #rrggbb, either case', () {
      final look = CrewLook.from({
        'color': '#3d5bff',
        'hat': 'wizard',
        'paint': {
          'hat': '#112233',
          'hat_accent': '#AABBCC',
          'cheeks': '#ff0000',
        },
      }, 'seed');
      expect(look.paint, {
        'hat': hex(0x112233),
        'hat_accent': hex(0xAABBCC),
        'cheeks': hex(0xFF0000),
      });
    });

    test('drops unknown slots and invalid colours, keeping the valid ones', () {
      final look = CrewLook.from({
        'paint': {
          'hat': '#112233',
          'cape': '#112233', // not a slot
          'eyes': '112233', // no #
          'face': '#12345', // short
          'face_accent': '#1234567', // long
          'cheeks': 'red',
          'tool': 12345,
          'outfit': null,
        },
      }, 'seed');
      expect(look.paint, {'hat': hex(0x112233)});
    });

    test('is empty when absent or not a map', () {
      expect(CrewLook.from({'hat': 'cap'}, 'seed').paint, isEmpty);
      expect(CrewLook.from({'paint': 'hat'}, 'seed').paint, isEmpty);
      expect(
        CrewLook.from({
          'paint': ['#112233'],
        }, 'seed').paint,
        isEmpty,
      );
      expect(CrewLook.from(null, 'seed').paint, isEmpty);
    });

    test('a bad paint does not reset the other fields', () {
      final look = CrewLook.from({
        'color': '#22c55e',
        'eyes': 'visor',
        'hat': 'crown',
        'face': 'duckbill',
        'paint': 7,
      }, 'seed');
      expect(look.color, hex(0x22C55E));
      expect([look.eyes, look.hat, look.face], ['visor', 'crown', 'duckbill']);
    });
  });

  group('CrewLook.resolvePaint', () {
    test('unpainted: each piece in its own colours, body and glow tokens follow the body', () {
      final bandana = CrewLook.from({
        'color': '#3d5bff',
        'hat': 'bandana',
      }, 's').resolvePaint();
      expect(bandana.hat!.main, hex(0x3D5BFF)); // cloth = body
      expect(bandana.hat!.accent, hex(0xFFFFFF));
      expect(bandana.hat!.mainPainted || bandana.hat!.accentPainted, isFalse);

      final phones = CrewLook.from({
        'color': '#3d5bff',
        'hat': 'headphones',
      }, 's').resolvePaint();
      expect(phones.hat!.accent, shade(hex(0x3D5BFF), 0.55)); // lights = glow

      final straw = CrewLook.from({
        'color': '#3d5bff',
        'hat': 'straw',
      }, 's').resolvePaint();
      expect(straw.hat!.main, hex(0xE8C36A));
      expect(straw.hat!.accent, hex(0x3D5BFF)); // band = body

      expect(straw.eyes, hex(0x14142B));
      expect(straw.cheeks, hex(0xFF7AA8));
    });

    test('painted slots win and are flagged; the unpainted one of the pair keeps its own', () {
      final r = CrewLook.from({
        'hat': 'kerchief',
        'face': 'duckbill-scar',
        'paint': {
          'hat_accent': '#00ff00',
          'face': '#101010',
          'eyes': '#ff00ff',
          'cheeks': '#0000ff',
        },
      }, 's').resolvePaint();
      expect(r.hat!.main, hex(0x1D1D24));
      expect(r.hat!.mainPainted, isFalse);
      expect(r.hat!.accent, hex(0x00FF00));
      expect(r.hat!.accentPainted, isTrue);
      expect(r.face!.main, hex(0x101010));
      expect(r.face!.accent, hex(0x14142B)); // scar
      expect(r.eyes, hex(0xFF00FF));
      expect(r.cheeks, hex(0x0000FF));
    });

    test('no hat or no bill: nothing to paint, even with a painted slot', () {
      final r = CrewLook.from({
        'hat': 'none',
        'face': 'none',
        'paint': {'hat': '#112233', 'face': '#112233'},
      }, 's').resolvePaint();
      expect(r.hat, isNull);
      expect(r.face, isNull);
    });

    test('painting changes the look (the painter repaints)', () {
      final a = CrewLook.from({'hat': 'cap'}, 's');
      final b = CrewLook.from({
        'hat': 'cap',
        'paint': {'hat': '#112233'},
      }, 's');
      expect(a, isNot(b));
      expect(a, CrewLook.from({'hat': 'cap'}, 's'));
    });
  });
}
