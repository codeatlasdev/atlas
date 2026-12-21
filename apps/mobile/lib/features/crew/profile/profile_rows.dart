/// The inset-list vocabulary of the profile: group, row, section, and the segmented pickers
/// (short replies) that sit in rows.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

/// An inset group: a title above one rounded card of rows with hairlines between them.
class ProfileGroup extends StatelessWidget {
  const ProfileGroup({super.key, required this.children, this.title});
  final String? title;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Padding(
      padding: const EdgeInsets.only(bottom: Space.lg),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (title != null)
            Padding(
              padding: const EdgeInsets.only(left: Space.md, bottom: Space.sm),
              child: Text(
                title!,
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(fontWeight: FontWeight.w600, color: c.muted),
              ),
            ),
          ClipRRect(
            borderRadius: BorderRadius.circular(20),
            child: ColoredBox(
              color: c.raised,
              child: Column(
                children: [
                  for (var i = 0; i < children.length; i++) ...[
                    if (i > 0)
                      Divider(
                        height: 1,
                        thickness: 1,
                        indent: Space.md,
                        color: c.borderSubtle,
                      ),
                    children[i],
                  ],
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// One row of a [ProfileGroup]: a label with a control, or tappable text.
class ProfileRow extends StatelessWidget {
  const ProfileRow({
    super.key,
    this.label,
    this.icon,
    this.child,
    this.trailingText,
    this.onTap,
    this.danger = false,
  });
  final String? label;
  final IconData? icon;
  final Widget? child;
  final String? trailingText;
  final VoidCallback? onTap;
  final bool danger;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final fg = danger ? c.error : c.text;
    Widget body;
    if (label != null && child != null) {
      body = Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            label!,
            style: Theme.of(context).textTheme.bodyLarge!
                .copyWith(fontWeight: FontWeight.w600, color: fg),
          ),
          const SizedBox(height: Space.md),
          child!,
        ],
      );
    } else if (label != null) {
      body = Row(
        children: [
          if (icon != null) ...[
            Icon(icon, size: 20, color: danger ? c.error : c.muted),
            const SizedBox(width: Space.md),
          ],
          Expanded(
            child: Text(
              label!,
              style: Theme.of(context).textTheme.bodyLarge!
                  .copyWith(fontWeight: FontWeight.w500, color: fg),
            ),
          ),
          if (trailingText != null)
            Flexible(
              child: Text(
                trailingText!,
                textAlign: TextAlign.end,
                style: Theme.of(context).textTheme.bodyLarge!
                    .copyWith(color: c.accent),
              ),
            ),
          if (onTap != null && !danger) ...[
            const SizedBox(width: Space.xs),
            Icon(Icons.chevron_right_rounded, color: c.faint, size: 20),
          ],
        ],
      );
    } else {
      body = Row(
        children: [
          Expanded(child: child ?? const SizedBox()),
          if (onTap != null)
            Icon(Icons.edit_outlined, size: 16, color: c.faint),
        ],
      );
    }
    return InkWell(
      onTap: onTap,
      child: ConstrainedBox(
        // A row you can tap is at least the 48 dp a thumb needs.
        constraints: BoxConstraints(minHeight: onTap == null ? 0 : 48),
        child: Align(
          alignment: Alignment.centerLeft,
          child: Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: Space.md,
              vertical: Space.md,
            ),
            child: body,
          ),
        ),
      ),
    );
  }
}

class ProfileSection extends StatelessWidget {
  const ProfileSection({super.key, required this.title, required this.child});
  final String title;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [SectionHeader(title), child],
    );
  }
}

class ShortRepliesRow extends StatelessWidget {
  const ShortRepliesRow({
    super.key,
    required this.value,
    required this.onChanged,
  });
  final bool? value;
  final void Function(bool?) onChanged;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            Expanded(
              child: Text(
                context
                    .l10n
                    .mobile_crew_profile_profile_rows_summarize_long_replies_cheap,
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(color: c.muted),
              ),
            ),
          ],
        ),
        const SizedBox(height: Space.sm),
        SegmentedChoice(
          options: [
            (
              'crew',
              context.l10n.mobile_crew_profile_profile_rows_crew_default,
            ),
            ('on', context.l10n.mobile_crew_profile_profile_rows_on),
            ('off', context.l10n.mobile_crew_settings_agui_off),
          ],
          value: value == true
              ? 'on'
              : value == false
              ? 'off'
              : 'crew',
          onChanged: (v) => onChanged(
            v == 'on'
                ? true
                : v == 'off'
                ? false
                : null,
          ),
        ),
      ],
    );
  }
}

/// A pill-shaped choice: the selected option sits on a sliding rounded thumb. Labels never wrap or get cut: when they do
/// not all fit side by side at the reader's text size (the largest Dynamic Type, a long translation, a narrow phone) the
/// options stack, one full-width row each, and a label may wrap in its row (Material's SegmentedButton broke "Crew default"
/// in two next to its checkmark and cut "Padrão" to "Pad…").
/// The pill is drawn 40 dp high; each option is hit over the 48 dp around it.
class SegmentedChoice extends StatelessWidget {
  const SegmentedChoice({
    super.key,
    required this.options,
    required this.value,
    this.onChanged,
  });
  final List<(String, String)> options;
  final String value;
  final void Function(String)? onChanged;

  static const _pad = 3.0;
  static const _inset = 12.0;

  /// Whether every label fits one line in its segment of a pill [width] wide, at the text scale and style it is drawn in.
  bool _fits(BuildContext context, TextStyle style, double width) {
    final segment = (width - 2 * _pad) / options.length - 2 * _inset;
    final scaler = MediaQuery.textScalerOf(context);
    for (final (_, label) in options) {
      final painter = TextPainter(
        text: TextSpan(
          text: label,
          // The selected option is the widest: measure every label in its bold.
          style: style.copyWith(fontWeight: FontWeight.w600),
        ),
        textDirection: Directionality.of(context),
        textScaler: scaler,
        maxLines: 1,
      )..layout();
      final w = painter.width;
      painter.dispose();
      if (w > segment) return false;
    }
    return true;
  }

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final style = Theme.of(context).textTheme.bodyMedium!;
    final index = options
        .indexWhere((o) => o.$1 == value)
        .clamp(0, options.length - 1);
    TextStyle labelStyle(bool selected) => style.copyWith(
      fontWeight: selected ? FontWeight.w600 : FontWeight.w500,
      color: selected ? c.text : c.muted,
    );
    Widget tap(String v, Widget child) => Semantics(
      button: true,
      selected: v == value,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTap: onChanged == null || v == value
            ? null
            : () {
                HapticFeedback.selectionClick();
                onChanged!(v);
              },
        child: child,
      ),
    );
    return Opacity(
      opacity: onChanged == null ? .5 : 1,
      child: LayoutBuilder(
        builder: (_, box) {
          if (!_fits(context, style, box.maxWidth)) {
            // Stacked: the selected row carries the thumb.
            return DecoratedBox(
              decoration: BoxDecoration(
                color: c.ground,
                borderRadius: BorderRadius.circular(20),
              ),
              child: Padding(
                padding: const EdgeInsets.all(_pad),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    for (final (v, label) in options)
                      tap(
                        v,
                        AnimatedContainer(
                          duration: Motion.normal,
                          curve: Curves.easeOutCubic,
                          constraints: const BoxConstraints(minHeight: 48),
                          padding: const EdgeInsets.symmetric(
                            horizontal: _inset,
                            vertical: Space.sm,
                          ),
                          alignment: Alignment.center,
                          decoration: BoxDecoration(
                            color: v == value ? c.overlay : null,
                            borderRadius: BorderRadius.circular(17),
                          ),
                          child: Text(
                            label,
                            textAlign: TextAlign.center,
                            style: labelStyle(v == value),
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            );
          }
          final w = (box.maxWidth - 2 * _pad) / options.length;
          return SizedBox(
            height: 48,
            child: Stack(
              children: [
                // The pill and its thumb: what the eye sees.
                Positioned.fill(
                  top: 4,
                  bottom: 4,
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      color: c.ground,
                      borderRadius: BorderRadius.circular(20),
                    ),
                  ),
                ),
                AnimatedPositioned(
                  duration: Motion.normal,
                  curve: Curves.easeOutCubic,
                  left: _pad + w * index,
                  width: w,
                  top: 7,
                  bottom: 7,
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      color: c.overlay,
                      borderRadius: BorderRadius.circular(17),
                    ),
                  ),
                ),
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: _pad),
                  child: Row(
                    children: [
                      for (final (v, label) in options)
                        Expanded(
                          child: tap(
                            v,
                            Center(
                              child: AnimatedDefaultTextStyle(
                                duration: Motion.fast,
                                style: labelStyle(v == value),
                                child: Text(
                                  label,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                ),
                              ),
                            ),
                          ),
                        ),
                    ],
                  ),
                ),
              ],
            ),
          );
        },
      ),
    );
  }
}
