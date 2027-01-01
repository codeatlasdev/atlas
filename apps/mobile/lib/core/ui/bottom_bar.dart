import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

/// The app's tabs, in bar order; the first is where the app opens.
enum AtlasTab { agents, projects, inbox }

/// The bar fixed to the bottom edge: full width, opaque, one line on top, the system's inset inside it.
/// Screens end above it. Every label has the same size and weight on one line; when the phone's text size
/// would not fit them all, the bar shows the icons alone, which keep their names for a screen reader.
class AtlasBottomBar extends StatelessWidget {
  const AtlasBottomBar({
    super.key,
    required this.currentIndex,
    required this.onTabSelected,
    this.agentsCount = 0,
    this.inboxCount = 0,
  });

  final int currentIndex;
  final ValueChanged<int> onTabSelected;

  /// Agents waiting on the person; the badge of the Agents tab.
  final int agentsCount;

  /// News not read yet and what broke; the badge of the Inbox tab. Never what [agentsCount] counts.
  final int inboxCount;

  static const double minHeight = 56;
  static const double _icon = 24;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final tabs = [
      (
        tab: AtlasTab.agents,
        label: l.mobile_agents_tab_title,
        icon: Icons.smart_toy_outlined,
        filled: Icons.smart_toy_rounded,
        count: agentsCount,
      ),
      (
        tab: AtlasTab.projects,
        label: l.mobile_chat_tab_projects,
        icon: Icons.folder_outlined,
        filled: Icons.folder_rounded,
        count: 0,
      ),
      (
        tab: AtlasTab.inbox,
        label: l.mobile_ui_floating_tab_bar_inbox,
        icon: Icons.notifications_none_rounded,
        filled: Icons.notifications_rounded,
        count: inboxCount,
      ),
    ];
    final style = Theme.of(context).textTheme.labelSmall!.copyWith(height: 1.2);
    final scaler = MediaQuery.textScalerOf(context);
    return DecoratedBox(
      decoration: BoxDecoration(
        color: c.raised,
        border: Border(top: BorderSide(color: c.border)),
      ),
      child: SafeArea(
        top: false,
        child: LayoutBuilder(
          builder: (context, box) {
            final slot = box.maxWidth / tabs.length;
            var widest = 0.0;
            var line = 0.0;
            for (final t in tabs) {
              final p = TextPainter(
                text: TextSpan(text: t.label, style: style),
                textDirection: Directionality.of(context),
                textScaler: scaler,
                maxLines: 1,
              )..layout();
              widest = math.max(widest, p.width);
              line = math.max(line, p.height);
              p.dispose();
            }
            final named = widest <= slot - Space.sm;
            return SizedBox(
              height: named
                  ? math.max(minHeight, _icon + line + Space.md)
                  : minHeight,
              child: Row(
                children: [
                  for (final t in tabs)
                    Expanded(
                      child: _item(
                        context,
                        tab: t.tab,
                        label: t.label,
                        icon: currentIndex == t.tab.index ? t.filled : t.icon,
                        count: t.count,
                        style: named ? style : null,
                      ),
                    ),
                ],
              ),
            );
          },
        ),
      ),
    );
  }

  Widget _item(
    BuildContext context, {
    required AtlasTab tab,
    required String label,
    required IconData icon,
    required int count,
    required TextStyle? style,
  }) {
    final c = AtlasColors.of(context);
    final selected = currentIndex == tab.index;
    final color = selected ? c.accent : c.muted;
    // Hidden while its own tab is open: you are reading it.
    final badge = count > 0 && !selected;
    return Semantics(
      label: count > 0
          ? context.l10n.mobile_ui_floating_tab_bar_waiting(label, count)
          : label,
      button: true,
      selected: selected,
      excludeSemantics: true,
      onTap: () => onTabSelected(tab.index),
      child: InkResponse(
        containedInkWell: true,
        highlightShape: BoxShape.rectangle,
        onTap: () {
          if (!selected) HapticFeedback.selectionClick();
          onTabSelected(tab.index);
        },
        child: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            Stack(
              clipBehavior: Clip.none,
              children: [
                Icon(icon, color: color, size: _icon),
                if (badge)
                  // Beside the icon and above its lower edge, so it never reaches the label.
                  Positioned(
                    left: _icon / 2 + 2,
                    top: -5,
                    child: Container(
                      constraints: const BoxConstraints(minWidth: 16),
                      height: 16,
                      padding: const EdgeInsets.symmetric(
                        horizontal: Space.xs,
                      ),
                      decoration: BoxDecoration(
                        color: c.accent,
                        borderRadius: BorderRadius.circular(8),
                        border: Border.all(color: c.raised, width: 1.5),
                      ),
                      alignment: Alignment.center,
                      child: Text(
                        count > 99 ? '99+' : '$count',
                        textScaler: TextScaler.noScaling,
                        style: Theme.of(context).textTheme.labelSmall!.copyWith(
                          color: c.onAccent,
                          fontWeight: FontWeight.w800,
                          fontSize: 10,
                          height: 1,
                        ),
                      ),
                    ),
                  ),
              ],
            ),
            if (style != null) ...[
              const SizedBox(height: Space.xs),
              Text(
                label,
                maxLines: 1,
                softWrap: false,
                style: style.copyWith(color: color),
              ),
            ],
          ],
        ),
      ),
    );
  }
}
