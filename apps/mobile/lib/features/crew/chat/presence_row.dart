/// Who else has this chat open, above the composer (#1316): their initials, and "Luan is typing…" while one of them writes.
/// Drawn only when somebody else is here; a chat of one person never shows it.
library;

import 'dart:math';

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_people.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/chat/presence.dart';

/// The line for [others]: who is typing, else who is here.
String presenceLine(AppLocalizations l, List<Here> others, CrewPeople? people) {
  String name(Here h) => people?.nameOf(h.id) ?? h.name;
  final typing = [
    for (final h in others)
      if (h.typing) name(h),
  ];
  final names = typing.isNotEmpty ? typing : [for (final h in others) name(h)];
  if (names.isEmpty) return '';
  if (names.length == 1) {
    return typing.isNotEmpty
        ? l.mobile_crew_people_typing_one(names[0])
        : l.mobile_crew_people_here_one(names[0]);
  }
  if (names.length == 2) {
    return typing.isNotEmpty
        ? l.mobile_crew_people_typing_two(names[0], names[1])
        : l.mobile_crew_people_here_two(names[0], names[1]);
  }
  return typing.isNotEmpty
      ? l.mobile_crew_people_typing_many(names[0], names.length - 1)
      : l.mobile_crew_people_here_many(names[0], names.length - 1);
}

/// The height [PresenceRow] takes at the reader's text size: reserved under the thread of a shared chat, so the row appears
/// and goes away without the last message moving, and never covers its last line at the largest text size.
double presenceRowHeight(BuildContext context) =>
    max(22.0, MediaQuery.textScalerOf(context).scale(12) * 1.5) + Space.xs;

class PresenceRow extends StatelessWidget {
  const PresenceRow({super.key, required this.others, required this.people});

  final List<Here> others;
  final CrewPeople? people;

  @override
  Widget build(BuildContext context) {
    if (others.isEmpty) return const SizedBox.shrink();
    final c = AtlasColors.of(context);
    final line = presenceLine(context.l10n, others, people);
    final typing = others.any((h) => h.typing);
    return Padding(
      padding: const EdgeInsets.fromLTRB(Space.md, 0, Space.md, Space.xs),
      child: Semantics(
        liveRegion: true,
        label: line,
        child: ExcludeSemantics(
          child: Row(
            children: [
              for (final h in others.take(3))
                Padding(
                  padding: const EdgeInsets.only(right: Space.xs),
                  child: CircleAvatar(
                    radius: 11,
                    backgroundColor: c.raised,
                    child: Text(
                      initialsOf(people?.nameOf(h.id) ?? h.name),
                      style: Theme.of(context).textTheme.labelSmall!
                          .copyWith(color: c.text, fontWeight: FontWeight.w700),
                    ),
                  ),
                ),
              const SizedBox(width: Space.xs),
              Flexible(
                child: Text(
                  line,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: Theme.of(context).textTheme.bodySmall!.copyWith(
                    color: typing ? c.text : c.muted,
                    fontWeight: typing ? FontWeight.w600 : FontWeight.w400,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// The initials of [name]: the first letter of its first two words.
String initialsOf(String name) {
  final words = name.trim().split(RegExp(r'\s+')).where((w) => w.isNotEmpty);
  return words.take(2).map((w) => w.substring(0, 1).toUpperCase()).join();
}
