import 'package:material_ui/material_ui.dart';
import 'package:go_router/go_router.dart';

import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/atlas_logo.dart';
import 'package:atlas_mobile/core/links.dart';
import 'package:atlas_mobile/core/ui/motion_loop.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';

/// The desktop's panel card: base fill, hairline border, 12 px radius. Pressable when
/// [onTap] is set (subtle scale + hover fill).
class AtlasCard extends StatefulWidget {
  const AtlasCard({
    super.key,
    required this.child,
    this.onTap,
    this.padding = const EdgeInsets.all(Space.md),
    this.margin = const EdgeInsets.only(bottom: Space.sm),
    this.accent,
  });

  final Widget child;
  final VoidCallback? onTap;
  final EdgeInsets padding;
  final EdgeInsets margin;

  /// Coloured left edge (e.g. a failed service, an agent that needs you).
  final Color? accent;

  @override
  State<AtlasCard> createState() => _AtlasCardState();
}

class _AtlasCardState extends State<AtlasCard> {
  bool _down = false;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final card = AnimatedContainer(
      duration: Motion.fast,
      curve: Motion.ease,
      margin: widget.margin,
      width: double.infinity,
      decoration: BoxDecoration(
        color: _down ? Color.alphaBlend(c.hover, c.base) : c.base,
        borderRadius: BorderRadius.circular(Space.radius),
        border: Border.all(color: c.borderSubtle),
      ),
      clipBehavior: Clip.antiAlias,
      child: Stack(
        children: [
          Padding(padding: widget.padding, child: widget.child),
          if (widget.accent != null)
            Positioned(
              left: 0,
              top: 0,
              bottom: 0,
              child: Container(width: 3, color: widget.accent),
            ),
        ],
      ),
    );
    if (widget.onTap == null) return card;
    return Semantics(
      button: true,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTapDown: (_) => setState(() => _down = true),
        onTapCancel: () => setState(() => _down = false),
        onTapUp: (_) => setState(() => _down = false),
        onTap: widget.onTap,
        child: AnimatedScale(
          scale: _down ? .985 : 1,
          duration: Motion.fast,
          curve: Motion.ease,
          child: card,
        ),
      ),
    );
  }
}

/// A state dot; [pulse] adds the desktop's breathing halo (running work, waiting on you).
class StatusDot extends StatefulWidget {
  const StatusDot({
    super.key,
    required this.color,
    this.pulse = false,
    this.size = 8,
  });

  final Color color;
  final bool pulse;
  final double size;

  @override
  State<StatusDot> createState() => _StatusDotState();
}

class _StatusDotState extends State<StatusDot>
    with SingleTickerProviderStateMixin, MotionLoop<StatusDot> {
  @override
  Duration get loopDuration => const Duration(milliseconds: 1400);

  @override
  bool get loopWhile => widget.pulse;

  @override
  Widget build(BuildContext context) {
    final s = widget.size;
    return SizedBox.square(
      dimension: s * 2.2,
      child: AnimatedBuilder(
        animation: loop,
        builder: (_, _) => Stack(
          alignment: Alignment.center,
          children: [
            if (widget.pulse)
              Container(
                width: s * (1 + 1.2 * loop.value),
                height: s * (1 + 1.2 * loop.value),
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  color: widget.color.withValues(alpha: .35 * (1 - loop.value)),
                ),
              ),
            AnimatedContainer(
              duration: Motion.normal,
              width: s,
              height: s,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: widget.color,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// A tab's title ("Crew", "Inbox", "Settings") with its controls on the same line: every tab opens the same
/// way, at the same height. It sits at the top of the tab's scroll view, under the status bar.
class TabTitle extends StatelessWidget {
  const TabTitle(
    this.title, {
    super.key,
    this.actions = const [],
    this.gear = false,
  });

  final String title;

  /// Ends the first line with the way to Settings: the tabs' root screens have it.
  final bool gear;

  /// Small controls at the end of the line (a pill button, an options menu).
  final List<Widget> actions;

  // A line while the controls fit beside the title; when they would leave it too little room (the largest text
  // size) the whole controls move under it, so the title never breaks inside a word ("Cr" / "ew").
  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(Space.lg, Space.md, Space.sm, Space.md),
    // The gear stands outside what wraps, so it keeps its corner at any text size.
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Expanded(child: _line(context)),
        if (gear) const SettingsButton(),
      ],
    ),
  );

  Widget _line(BuildContext context) => ConstrainedBox(
      constraints: const BoxConstraints(
        minWidth: double.infinity,
        minHeight: kMinInteractiveDimension,
      ),
      child: Wrap(
        alignment: WrapAlignment.spaceBetween,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          // A tab's screen opened over another says how to leave it.
          if (ModalRoute.of(context)?.canPop ?? false) const BackButton(),
          Semantics(
            header: true,
            // A title wider than the screen (pt-BR "Configurações" at the largest text size) shrinks to the line
            // instead of breaking inside the word.
            child: FittedBox(
              fit: BoxFit.scaleDown,
              alignment: AlignmentDirectional.centerStart,
              child: Text(title, style: Theme.of(context).textTheme.titleLarge),
            ),
          ),
          if (actions.isNotEmpty)
            Wrap(
              crossAxisAlignment: WrapCrossAlignment.center,
              children: actions,
            ),
        ],
      ),
    );
}

/// The gear at the top right of each tab's root screen.
class SettingsButton extends StatelessWidget {
  const SettingsButton({super.key});

  @override
  Widget build(BuildContext context) => IconButton(
    tooltip: context.l10n.mobile_app_settings,
    icon: const Icon(Icons.settings_rounded),
    color: AtlasColors.of(context).muted,
    onPressed: () => context.push('/settings'),
  );
}

/// Uppercase-free section title with an optional count and trailing control.
class SectionHeader extends StatelessWidget {
  const SectionHeader(this.title, {super.key, this.count, this.trailing});

  final String title;
  final int? count;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(2, Space.lg, 2, Space.sm),
      child: Wrap(
        alignment: WrapAlignment.spaceBetween,
        crossAxisAlignment: WrapCrossAlignment.center,
        runSpacing: Space.xs,
        children: [
          // Never wider than the header: a long title wraps inside it.
          LayoutBuilder(
            builder: (context, box) => ConstrainedBox(
              constraints: BoxConstraints(maxWidth: box.maxWidth),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Flexible(
                    child: Text(
                      title,
                      style: Theme.of(context).textTheme.titleSmall,
                    ),
                  ),
                  if (count != null) ...[
                    const SizedBox(width: Space.sm),
                    Text(
                      '$count',
                      style: Theme.of(context).textTheme.bodyMedium!
                          .copyWith(color: c.muted),
                    ),
                  ],
                ],
              ),
            ),
          ),
          ?trailing,
        ],
      ),
    );
  }
}

/// Centered logo, title, line and action, used for every empty and error state. A state the person can act
/// on outside the app (set something up on a computer) carries a [guide]: the docs page that walks them
/// through it, so the screen is a next step, not only a report.
class EmptyState extends StatelessWidget {
  const EmptyState({
    super.key,
    required this.title,
    required this.message,
    this.action,
    this.icon,
    this.guide,
  });

  final String title;
  final String message;
  final Widget? action;

  /// Defaults to the Atlas logo.
  final Widget? icon;

  /// (label, page): a link under the action, opened in the browser.
  final (String, Uri)? guide;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    // Centred while it fits, scrolls when it does not (large text, a short phone,
    // a long error message): a state screen must never hide its action.
    return LayoutBuilder(
      builder: (context, box) => SingleChildScrollView(
        child: ConstrainedBox(
          // Centred in the room it has; inside a list (unbounded height) it is just as
          // tall as its content.
          constraints: BoxConstraints(
            minHeight: box.hasBoundedHeight ? box.maxHeight : 0,
          ),
          child: Center(
            child: Padding(
              padding: const EdgeInsets.all(Space.xxl),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  icon ??
                      const Opacity(opacity: .9, child: AtlasLogo(size: 72)),
                  const SizedBox(height: Space.xl),
                  Text(
                    title,
                    style: Theme.of(context).textTheme.titleMedium,
                    textAlign: TextAlign.center,
                  ),
                  const SizedBox(height: Space.sm),
                  SelectableText(
                    message,
                    style: TextStyle(color: c.muted, height: 1.4),
                    textAlign: TextAlign.center,
                  ),
                  if (action != null) ...[
                    const SizedBox(height: Space.xl),
                    action!,
                  ],
                  if (guide case (final label, final uri)) ...[
                    SizedBox(height: action == null ? Space.lg : Space.sm),
                    TextButton.icon(
                      onPressed: () => openLink(uri),
                      iconAlignment: IconAlignment.end,
                      icon: const Icon(Icons.arrow_outward_rounded, size: 16),
                      label: Text(label),
                    ),
                  ],
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Fades and lifts its child in, [index] × [Motion.stagger] after first build.
class EnterFade extends StatefulWidget {
  const EnterFade({super.key, required this.child, this.index = 0});

  final Widget child;
  final int index;

  @override
  State<EnterFade> createState() => _EnterFadeState();
}

class _EnterFadeState extends State<EnterFade>
    with SingleTickerProviderStateMixin {
  late final AnimationController _a = AnimationController(
    vsync: this,
    duration: Motion.slow,
  );

  @override
  void initState() {
    super.initState();
    Future.delayed(Motion.stagger * widget.index.clamp(0, 12), () {
      if (mounted) _a.forward();
    });
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (Motion.reduced(context)) _a.value = 1;
  }

  @override
  void dispose() {
    _a.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final t = CurvedAnimation(parent: _a, curve: Motion.ease);
    return FadeTransition(
      opacity: t,
      child: SlideTransition(
        position: Tween(
          begin: const Offset(0, .04),
          end: Offset.zero,
        ).animate(t),
        child: widget.child,
      ),
    );
  }
}

/// [child] centred (and left-aligned) in a box at least 48 dp tall: the touch size
/// Material asks for, however small the label inside is. A bare `ConstrainedBox` would
/// leave the label at the top of the box.
class MinTapTarget extends StatelessWidget {
  const MinTapTarget({super.key, required this.child});
  final Widget child;

  @override
  Widget build(BuildContext context) => ConstrainedBox(
    constraints: const BoxConstraints(minHeight: 48),
    child: Align(alignment: Alignment.centerLeft, child: child),
  );
}

/// What sits before an [AtlasChip]'s label.
sealed class ChipLeading {
  const ChipLeading();
}

/// The state dot ([StatusDot], 6 px) in the chip's tone; [pulse] for running work or a wait on the user.
final class ChipDot extends ChipLeading {
  const ChipDot({this.pulse = false});
  final bool pulse;
}

/// An icon in the chip's tone.
final class ChipIcon extends ChipLeading {
  const ChipIcon(this.icon);
  final IconData icon;
}

/// The one chip: a state label, port or count (tinted capsule), a filter (`outlined` + `selected`) or a
/// status with a dot or icon. With [onTap] it is a button whose hit area is at least 48 dp however small the
/// capsule is; without it it is plain text in a capsule and takes no more room than that.
class AtlasChip extends StatelessWidget {
  const AtlasChip(
    this.label, {
    super.key,
    required this.tone,
    this.leading,
    this.selected = false,
    this.outlined = false,
    this.mono = false,
    this.wrap = false,
    this.onTap,
  });

  final String label;

  /// The colour of the text, dot and tint (an [AtlasColors] member).
  final Color tone;
  final ChipLeading? leading;

  /// A filter that is on: accent-tinted with an accent border. Meaningful with [outlined].
  final bool selected;

  /// The filter look: a neutral fill and hairline border that turn accent when [selected].
  final bool outlined;
  final bool mono;

  /// The label may take more lines instead of being cut with an ellipsis (a chip that must read in full at the
  /// largest text size).
  final bool wrap;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final fg = outlined ? (selected ? c.accent : c.muted) : tone;
    final lead = switch (leading) {
      ChipDot(:final pulse) => StatusDot(color: tone, pulse: pulse, size: 6),
      ChipIcon(:final icon) => Icon(icon, color: tone, size: 14),
      null => null,
    };
    final textTheme = Theme.of(context).textTheme;
    final text = Text(
      label,
      maxLines: wrap ? null : 1,
      overflow: wrap ? TextOverflow.clip : TextOverflow.ellipsis,
      style: (outlined ? textTheme.bodyMedium! : textTheme.bodySmall!).copyWith(
        color: fg,
        fontWeight: FontWeight.w600,
        fontFamily: mono ? monoFamily : null,
        fontFamilyFallback: mono ? monoFallback : null,
      ),
    );
    final capsule = DecoratedBox(
      decoration: BoxDecoration(
        color: outlined
            ? (selected ? c.accent.withValues(alpha: .16) : c.base)
            : tone.withValues(alpha: leading is ChipDot ? .12 : .14),
        borderRadius: BorderRadius.circular(999),
        border: outlined
            ? Border.all(color: selected ? c.accent : c.borderSubtle)
            : null,
      ),
      child: Padding(
        padding: outlined
            ? const EdgeInsets.symmetric(
                horizontal: Space.md,
                vertical: Space.sm,
              )
            : leading is ChipDot
            ? const EdgeInsets.fromLTRB(2, 2, Space.md, 2)
            : const EdgeInsets.symmetric(horizontal: Space.sm, vertical: 3),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            ?lead,
            if (leading is ChipIcon) const SizedBox(width: Space.xs),
            Flexible(child: text),
          ],
        ),
      ),
    );
    if (onTap == null) return capsule;
    // The capsule is small; the touch area around it is not.
    return Semantics(
      button: true,
      selected: selected,
      child: InkResponse(
        onTap: onTap,
        radius: 24,
        child: ConstrainedBox(
          constraints: const BoxConstraints(minWidth: 48, minHeight: 48),
          child: Center(widthFactor: 1, heightFactor: 1, child: capsule),
        ),
      ),
    );
  }
}
