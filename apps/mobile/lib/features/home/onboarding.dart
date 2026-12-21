import 'dart:math' show max;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/links.dart';
import 'package:atlas_mobile/core/ui/atlas_logo.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/home/home_screen.dart';
import 'package:atlas_mobile/features/home/onboarding_art.dart';

/// First run (no computer paired yet, or debug before finishing it this launch): three short pages, then
/// how to pair. The shell shows it full screen, over the tabs.
class Onboarding extends ConsumerStatefulWidget {
  const Onboarding({super.key});

  @override
  ConsumerState<Onboarding> createState() => _OnboardingState();
}

class _Page {
  const _Page(this.title, this.body, this.art);
  final String title;
  final String body;
  final Widget Function(BuildContext) art;
}

class _OnboardingState extends ConsumerState<Onboarding> {
  final _pages = PageController();
  int _i = 0;

  late final _content = <_Page>[
    _Page(
      context.l10n.mobile_home_onboarding_computer_pocket,
      context.l10n.mobile_home_onboarding_projects_services_agents,
      (_) => const AtlasLogo(size: 148, animated: true),
    ),
    _Page(
      context.l10n.mobile_home_onboarding_no_account_straight_computer,
      context.l10n.mobile_home_onboarding_phone_talks_computer_directly,
      (_) => const SecureLinkArt(),
    ),
    _Page(
      context.l10n.mobile_home_onboarding_keep_agents_moving,
      context.l10n.mobile_home_onboarding_see_what_each_agent,
      (_) => const AgentStoryArt(),
    ),
  ];

  bool get _last => _i == _content.length;

  @override
  void dispose() {
    _pages.dispose();
    super.dispose();
  }

  void _finish() => ref.read(onboardingSeenProvider.notifier).state = true;

  void _next() => _pages.nextPage(duration: Motion.slow, curve: Motion.ease);

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    // A computer is already paired (debug shows the onboarding anyway): the last page opens it.
    final paired = ref.watch(pairedDevicesProvider).value?.isNotEmpty ?? false;
    return SafeArea(
      child: Column(
        children: [
          Align(
            alignment: Alignment.topRight,
            child: AnimatedOpacity(
              opacity: _last ? 0 : 1,
              duration: Motion.normal,
              child: TextButton(
                onPressed: _last
                    ? null
                    : () => _pages.animateToPage(
                        _content.length,
                        duration: Motion.slow,
                        curve: Motion.ease,
                      ),
                child: Text(
                  context.l10n.mobile_home_onboarding_skip,
                  style: TextStyle(color: c.muted),
                ),
              ),
            ),
          ),
          Expanded(
            // A size change (the app back from the background, a system prompt dismissed) moves the scroll
            // to the same page without notifying its listeners, after the pages were laid out against the
            // stale position: the pages are redrawn when the scroll's measurements change, or the current one
            // stays faded out (regression, iPhone 2026-11-16: the last page came back empty).
            child: NotificationListener<ScrollMetricsNotification>(
              onNotification: (_) {
                if (mounted) setState(() {});
                return false;
              },
              child: PageView(
                controller: _pages,
                onPageChanged: (i) => setState(() => _i = i),
                children: [
                  for (var i = 0; i < _content.length; i++)
                    _Parallax(
                      controller: _pages,
                      index: i,
                      current: _i,
                      art: _content[i].art(context),
                      child: _PageText(page: _content[i]),
                    ),
                  _Parallax(
                    controller: _pages,
                    index: _content.length,
                    current: _i,
                    art: const ScanArt(),
                    child: _HowToPair(active: _last),
                  ),
                ],
              ),
            ),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(Space.xl, 0, Space.xl, Space.lg),
            child: Column(
              children: [
                _Dots(count: _content.length + 1, index: _i),
                const SizedBox(height: Space.xl),
                SizedBox(
                  width: double.infinity,
                  child: FilledButton(
                    onPressed: _last
                        ? () => paired ? _finish() : context.push('/pair')
                        : _next,
                    child: AnimatedSwitcher(
                      duration: Motion.normal,
                      child: Text(
                        _last
                            ? (paired
                                  ? context
                                        .l10n
                                        .mobile_home_onboarding_open_my_computer
                                  : context
                                        .l10n
                                        .mobile_home_onboarding_scan_pairing_code)
                            : context.l10n.common_action_continue,
                        key: ValueKey(_last),
                      ),
                    ),
                  ),
                ),
                const SizedBox(height: Space.sm),
                TextButton(
                  onPressed: () => openLink(AtlasLinks.privacy),
                  child: Text(
                    context.l10n.mobile_home_onboarding_privacy,
                    style: Theme.of(context).textTheme.bodySmall!
                        .copyWith(color: c.muted),
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

/// One onboarding page: the illustration and the text move at different speeds while
/// swiping (the art travels further and fades), so pages feel layered, not slid.
class _Parallax extends StatelessWidget {
  const _Parallax({
    required this.controller,
    required this.index,
    required this.current,
    required this.art,
    required this.child,
  });

  final PageController controller;
  final int index;

  /// The page the onboarding is on: where this page sits when the scroll position cannot say.
  final int current;
  final Widget art;
  final Widget child;

  /// How far the scroll is from page 0, in pages. Read at layout time, and only trusted while the
  /// viewport has a size: a frame with no size (iOS gives one when the app leaves the foreground or a
  /// system prompt covers it) makes `page` meaningless, and the last page came back at opacity 0 for good
  /// (regression, iPhone 2026-11-16).
  double _page() {
    if (controller.hasClients && controller.position.haveDimensions) {
      final p = controller.page;
      if (p != null &&
          p.isFinite &&
          controller.position.viewportDimension > 0) {
        return p;
      }
    }
    return current.toDouble();
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
    animation: controller,
    builder: (context, _) {
      final reduced = Motion.reduced(context);
      // Short screens / large text: the page scales down as a whole instead of overflowing. The position is
      // read here, in layout, so a change of size (which moves the scroll without notifying) recomputes it.
      return LayoutBuilder(
        builder: (context, box) {
          // -1 (one page left) .. 0 (centered) .. 1 (one page right)
          final d = (index - _page()).clamp(-1.0, 1.0);
          final w = box.maxWidth;
          return Padding(
            padding: const EdgeInsets.symmetric(horizontal: Space.xl),
            child: Center(
              child: FittedBox(
                fit: BoxFit.scaleDown,
                child: SizedBox(
                  // Never negative: a frame with no size (the app leaving the foreground) would throw here.
                  width: max(0, w - Space.xl * 2),
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Transform.translate(
                        offset: Offset(reduced ? 0 : d * w * .35, 0),
                        child: Opacity(
                          opacity: (1 - d.abs() * 1.4).clamp(0.0, 1.0),
                          child: Transform.scale(
                            scale: reduced ? 1 : 1 - d.abs() * .12,
                            // An illustration is a picture: its labels are drawn for a
                            // fixed canvas, so they do not follow the system text size
                            // (the page text under it does).
                            child: MediaQuery(
                              data: MediaQuery.of(context)
                                  .copyWith(textScaler: TextScaler.noScaling),
                              child: SizedBox(
                                height: 180,
                                child: Center(child: art),
                              ),
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(height: Space.xxl),
                      Transform.translate(
                        offset: Offset(reduced ? 0 : -d * w * .12, 0),
                        child: Opacity(
                          opacity: (1 - d.abs() * 1.2).clamp(0.0, 1.0),
                          child: child,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          );
        },
      );
    },
  );
}

class _PageText extends StatelessWidget {
  const _PageText({required this.page});
  final _Page page;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Column(
      children: [
        Text(
          page.title,
          textAlign: TextAlign.center,
          style: Theme.of(context).textTheme.headlineSmall
              ?.copyWith(fontWeight: FontWeight.w700, letterSpacing: -.4),
        ),
        const SizedBox(height: Space.md),
        Text(
          page.body,
          textAlign: TextAlign.center,
          style: Theme.of(context).textTheme.titleMedium!.copyWith(
            color: c.muted,
            height: 1.45,
            fontWeight: FontWeight.w400,
          ),
        ),
      ],
    );
  }
}

/// Slides and fades in when [active] turns on, [index] steps after the first.
class _StaggerIn extends StatelessWidget {
  const _StaggerIn({
    required this.active,
    required this.index,
    required this.child,
  });
  final bool active;
  final int index;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    const step = 110, base = 260;
    final total = base + step * index;
    return TweenAnimationBuilder<double>(
      tween: Tween(end: active || Motion.reduced(context) ? 1 : 0),
      duration: Duration(milliseconds: total),
      curve: Interval(step * index / total, 1, curve: Motion.ease),
      builder: (_, t, child) => Opacity(
        opacity: t,
        child: Transform.translate(
          offset: Offset(0, 14 * (1 - t)),
          child: child,
        ),
      ),
      child: child,
    );
  }
}

/// The last page: where the pairing code lives on the Mac.
class _HowToPair extends StatelessWidget {
  const _HowToPair({required this.active});

  /// The page is in view: its steps come in one after another.
  final bool active;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    Widget step(int n, String text, String? detail) => Padding(
      padding: const EdgeInsets.only(bottom: Space.lg),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Container(
            width: 28,
            height: 28,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color: c.accent.withValues(alpha: .15),
              shape: BoxShape.circle,
            ),
            child: Text(
              '$n',
              style: TextStyle(color: c.accent, fontWeight: FontWeight.w700),
            ),
          ),
          const SizedBox(width: Space.md),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                const SizedBox(height: Space.xs),
                Text(
                  text,
                  style: Theme.of(context).textTheme.titleMedium!
                      .copyWith(fontWeight: FontWeight.w600),
                ),
                if (detail != null) ...[
                  const SizedBox(height: 2),
                  Text(detail, style: TextStyle(color: c.muted, height: 1.4)),
                ],
              ],
            ),
          ),
        ],
      ),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          context.l10n.mobile_home_onboarding_pair_computer,
          style: Theme.of(context).textTheme.headlineSmall
              ?.copyWith(fontWeight: FontWeight.w700, letterSpacing: -.4),
        ),
        const SizedBox(height: Space.xl),
        _StaggerIn(
          active: active,
          index: 0,
          child: step(
            1,
            context.l10n.mobile_home_onboarding_open_atlas_desktop_mac,
            null,
          ),
        ),
        _StaggerIn(
          active: active,
          index: 1,
          child: step(
            2,
            context.l10n.mobile_home_onboarding_settings_mobile_pair_phone,
            context.l10n.mobile_home_onboarding_code_appears_two_minutes,
          ),
        ),
        _StaggerIn(
          active: active,
          index: 2,
          child: step(
            3,
            context.l10n.mobile_home_onboarding_scan_phone,
            context.l10n.mobile_home_onboarding_computer_must_stay_awake,
          ),
        ),
      ],
    );
  }
}

class _Dots extends StatelessWidget {
  const _Dots({required this.count, required this.index});
  final int count;
  final int index;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Row(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        for (var i = 0; i < count; i++)
          AnimatedContainer(
            duration: Motion.normal,
            curve: Motion.ease,
            margin: const EdgeInsets.symmetric(horizontal: 3),
            width: i == index ? 20 : 6,
            height: 6,
            decoration: BoxDecoration(
              color: i == index ? c.accent : c.border,
              borderRadius: BorderRadius.circular(3),
            ),
          ),
      ],
    );
  }
}
