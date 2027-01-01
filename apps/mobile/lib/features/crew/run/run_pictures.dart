/// The pictures of a run in the crew chat (contract F, R1 to R6 on the phone): the live one large, the settled ones in
/// a strip, and one full view over every picture of the conversation. Thumbnail first; the whole file only on open
/// (a capture has no thumbnail: it is its own file). The box is reserved from the known size before the bytes come,
/// and every way a picture can fail says so in words.
library;

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/route_page.dart';
import 'package:atlas_mobile/features/chat/viewer.dart';
import 'package:atlas_mobile/features/crew/chat/attachments.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/run/crew_run_provider.dart';
import 'package:atlas_mobile/features/crew/run/run_words.dart';

/// One picture of the conversation and where to ask for it.
class Shot {
  const Shot({
    required this.device,
    required this.crewmateId,
    required this.taskId,
    required this.picture,
    this.call,
  });
  final MacDevice device;
  final String crewmateId;
  final String taskId;
  final PictureItem picture;

  /// The call it came from.
  final ToolRow? call;

  (MacDevice, String, String, String) request({required bool thumb}) => (
    device,
    crewmateId,
    taskId,
    thumb && picture.hasThumb ? '${picture.name}.thumb' : picture.name!,
  );

  bool sameAs(Shot o) => taskId == o.taskId && picture.name == o.picture.name;
}

/// The page, file or device a picture is of, short enough for a caption.
String? pictureSubject(PictureItem p) {
  final t = p.target ?? p.alt;
  if (t == null || t.isEmpty) return null;
  final url = Uri.tryParse(t);
  if (url != null && url.hasAuthority) {
    return url.path.length > 1 ? url.path : url.authority;
  }
  return t.split('/').last;
}

/// The pictures a task's run said, without the person's own (those are its attachments) and without the ones that
/// could not be kept.
List<Shot> _runShots(Shot at, String taskId, List<RunItem> items) {
  final calls = {
    for (final i in items)
      if (i is ToolRow) i.callId: i,
  };
  return [
    for (final i in items)
      if (i is PictureItem &&
          i.origin != 'person' &&
          i.name != null &&
          i.state == null)
        Shot(
          device: at.device,
          crewmateId: at.crewmateId,
          taskId: taskId,
          picture: i,
          call: calls[i.callId],
        ),
  ];
}

/// Every picture of the chat [at] is in, in the order it happened: what the person sent, then what the run of each task
/// said, then the task's captures no event named. Only what this phone already read; a task the thread does not hold
/// has its run's.
List<Shot> conversationShots(WidgetRef ref, Shot at) {
  final thread = crewmateTasksProvider((at.device, at.crewmateId));
  final runs = ref.read(crewRunProvider(at.device).exists)
      ? ref.read(crewRunProvider(at.device))
      : const <String, RunState>{};
  final tasks = [...?(ref.read(thread.exists) ? ref.read(thread).value : null)]
    ..sort((a, b) => a.ts - b.ts);
  final out = <Shot>[];
  for (final task in tasks) {
    Shot shot(PictureItem p) => Shot(
      device: at.device,
      crewmateId: at.crewmateId,
      taskId: task.id,
      picture: p,
    );
    for (final a in task.ownerImages) {
      out.add(shot(PictureItem(name: a.name, alt: a.name, origin: 'person')));
    }
    final said = _runShots(at, task.id, runs[task.id]?.items ?? const []);
    out.addAll(said);
    final names = {for (final s in said) s.picture.name};
    for (final a in task.agentImages) {
      if (!names.contains(a.name)) {
        out.add(shot(PictureItem(name: a.name, alt: a.name)));
      }
    }
  }
  if (!tasks.any((t) => t.id == at.taskId)) {
    out.addAll(_runShots(at, at.taskId, runs[at.taskId]?.items ?? const []));
  }
  return out;
}

/// "Testing in the browser · /cart · 2:02 PM": the call in the live row's words, the page when they do not name it,
/// and when.
String pictureCaption(BuildContext context, Shot shot) {
  final words = shot.call == null ? null : callText(context.l10n, shot.call!);
  final page = pictureSubject(shot.picture);
  final at = shot.picture.at;
  return [
    ?words,
    if (page != null && !(words?.contains(page) ?? false)) page,
    if (at > 0)
      MaterialLocalizations.of(context).formatTimeOfDay(
        TimeOfDay.fromDateTime(DateTime.fromMillisecondsSinceEpoch(at)),
      ),
  ].join(' · ');
}

/// Why there is no picture to draw.
String _failure(AppLocalizations l, Object error) => error is AttachmentDenied
    ? l.mobile_crew_activity_picture_denied
    : l.mobile_crew_activity_picture_failed;

/// The box a picture of [p]'s size takes: contained, never upscaled, 16:10 when the size is unknown.
Size pictureBox(PictureItem p, double maxWidth, double maxHeight) {
  final w = (p.width ?? 0) > 0 ? p.width!.toDouble() : 640.0;
  final h = (p.height ?? 0) > 0 ? p.height!.toDouble() : 400.0;
  final scale = math.min(1.0, math.min(maxWidth / w, maxHeight / h));
  return Size(w * scale, math.max(1, h * scale));
}

/// One thumbnail in a box of [size]; a failed one is pressed to try again, a good one to open.
class PictureThumb extends ConsumerWidget {
  const PictureThumb({
    super.key,
    required this.shot,
    required this.size,
    required this.onOpen,
    this.fit = BoxFit.cover,
    this.words = false,
  });

  final Shot shot;
  final Size size;
  final VoidCallback onOpen;
  final BoxFit fit;

  /// There is room to say the state in words (the live box); a tile says it to a screen reader only.
  final bool words;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final p = shot.picture;
    final name = pictureSubject(p) ?? l.mobile_crew_activity_picture;

    Widget box(
      Widget child,
      String label,
      VoidCallback? onTap, [
      double? width,
    ]) => _ThumbBox(
      size: Size(width ?? size.width, size.height),
      label: label,
      onTap: onTap,
      child: child,
    );

    // A failure says why, in a tile too: it widens for the words, its height never changes.
    Widget state(
      IconData icon,
      String text, {
      VoidCallback? onTap,
      bool failure = true,
    }) {
      final said = words || failure;
      final width = said ? math.max(size.width, 132.0) : size.width;
      return box(
        Center(
          child: said
              ? Padding(
                  padding: const EdgeInsets.all(Space.xs),
                  child: ExcludeSemantics(
                    child: FittedBox(
                      fit: BoxFit.scaleDown,
                      child: SizedBox(
                        width: width - Space.sm,
                        child: Text(
                          text,
                          textAlign: TextAlign.center,
                          style: Theme.of(context).textTheme.bodySmall!
                              .copyWith(color: c.muted),
                        ),
                      ),
                    ),
                  ),
                )
              : Icon(icon, size: 18, color: c.muted),
        ),
        '$name, $text',
        onTap,
        words ? size.width : width,
      );
    }

    if (p.state == 'too_big') {
      return state(
        Icons.hide_image_outlined,
        l.mobile_crew_activity_picture_too_big,
      );
    }
    if (p.state != null || p.name == null) {
      return state(
        Icons.broken_image_outlined,
        l.mobile_crew_activity_picture_broken,
      );
    }
    final request = shot.request(thumb: true);
    return ref
        .watch(taskImageProvider(request))
        .when(
          skipLoadingOnReload: true,
          loading: () => state(
            Icons.image_outlined,
            l.mobile_crew_activity_picture_loading,
            failure: false,
          ),
          error: (e, _) => state(
            e is AttachmentDenied ? Icons.lock_outline : Icons.refresh_rounded,
            _failure(l, e),
            onTap: e is AttachmentDenied
                ? null
                : () => ref.invalidate(taskImageProvider(request)),
          ),
          data: (img) => box(
            Image.memory(
              img.bytes,
              fit: fit,
              gaplessPlayback: true,
              cacheWidth: (size.width * MediaQuery.devicePixelRatioOf(context))
                  .ceil(),
              errorBuilder: (_, _, _) => Center(
                child: Icon(Icons.broken_image_outlined, color: c.muted),
              ),
            ),
            l.mobile_crew_activity_picture_open(name),
            onOpen,
          ),
        );
  }
}

/// The reserved box of a thumbnail, whatever is in it.
class _ThumbBox extends StatelessWidget {
  const _ThumbBox({
    required this.size,
    required this.label,
    required this.onTap,
    required this.child,
  });
  final Size size;
  final String label;
  final VoidCallback? onTap;
  final Widget child;

  @override
  Widget build(BuildContext context) => Semantics(
    container: true,
    button: onTap != null,
    image: true,
    label: label,
    child: GestureDetector(
      onTap: onTap,
      child: ClipRRect(
        borderRadius: BorderRadius.circular(Space.radiusSm),
        child: SizedBox.fromSize(
          size: size,
          child: ColoredBox(
            color: AtlasColors.of(context).overlay,
            child: child,
          ),
        ),
      ),
    ),
  );
}

/// The settled pictures of a step or a turn: tiles 64 high that scroll sideways, always in sight.
class PictureStrip extends ConsumerWidget {
  const PictureStrip({super.key, required this.shots});
  final List<Shot> shots;

  static const height = 64.0;

  @override
  Widget build(BuildContext context, WidgetRef ref) => SizedBox(
    height: height,
    child: ListView.separated(
      scrollDirection: Axis.horizontal,
      itemCount: shots.length,
      separatorBuilder: (_, _) => const SizedBox(width: 6),
      itemBuilder: (context, i) {
        final p = shots[i].picture;
        final w = (p.width ?? 0) > 0 && (p.height ?? 0) > 0
            ? (height * p.width! / p.height!).clamp(40.0, 120.0)
            : 90.0;
        return PictureThumb(
          shot: shots[i],
          size: Size(w, height),
          onOpen: () => openShot(context, ref, shots, shots[i]),
        );
      },
    ),
  );
}

/// The pictures of what is happening now: the newest as wide as the column, at most 40% of the screen high, the
/// earlier ones as tiles under it. A burst swaps the large one at most every half second.
class PictureStage extends ConsumerStatefulWidget {
  const PictureStage({super.key, required this.shots});
  final List<Shot> shots;

  @override
  ConsumerState<PictureStage> createState() => _PictureStageState();
}

class _PictureStageState extends ConsumerState<PictureStage> {
  late Shot _shown = widget.shots.last;
  Timer? _hold;

  static const _minSwap = Duration(milliseconds: 500);

  @override
  void didUpdateWidget(PictureStage old) {
    super.didUpdateWidget(old);
    if (_hold == null) _swap();
  }

  void _swap() {
    final newest = widget.shots.last;
    if (newest.sameAs(_shown)) return;
    _shown = newest;
    _hold = Timer(_minSwap, () {
      _hold = null;
      if (mounted) setState(_swap);
    });
  }

  @override
  void dispose() {
    _hold?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final shots = widget.shots;
    final maxHeight = MediaQuery.sizeOf(context).height * .4;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        LayoutBuilder(
          builder: (context, limits) {
            final shape = pictureBox(
              _shown.picture,
              limits.maxWidth,
              maxHeight,
            );
            // A tiny picture (an icon) keeps a box its words fit in, and is not scaled up to it.
            final size = Size(
              math.max(shape.width, 132),
              math.max(shape.height, 72),
            );
            return AnimatedSwitcher(
              duration: Motion.reduced(context) ? Duration.zero : Motion.fast,
              child: PictureThumb(
                key: ValueKey((_shown.taskId, _shown.picture.name)),
                shot: _shown,
                size: size,
                fit: BoxFit.scaleDown,
                words: true,
                onOpen: () => openShot(context, ref, shots, _shown),
              ),
            );
          },
        ),
        Padding(
          padding: const EdgeInsets.only(top: Space.xs),
          child: Text(
            [
              pictureCaption(context, _shown),
              if (shots.length > 1)
                context.l10n.mobile_crew_activity_picture_times(shots.length),
            ].join(' · '),
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
        ),
        if (shots.length > 1) ...[
          const SizedBox(height: Space.xs),
          PictureStrip(shots: shots.sublist(0, shots.length - 1)),
        ],
      ],
    );
  }
}

/// Opens the full view at [at], over every picture of the conversation ([near] when the thread is not read).
void openShot(BuildContext context, WidgetRef ref, List<Shot> near, Shot at) {
  var shots = conversationShots(ref, at);
  var index = shots.indexWhere(at.sameAs);
  if (index < 0) {
    shots = [
      for (final s in near)
        if (s.picture.state == null && s.picture.name != null) s,
    ];
    index = math.max(0, shots.indexWhere(at.sameAs));
  }
  if (shots.isEmpty) return;
  pushScreen<void>(
    context,
    PictureViewer(shots: shots, index: index),
    root: true,
  );
}

/// The whole picture: swipe sideways for the others, pinch to 8 times, swipe down to close.
class PictureViewer extends StatefulWidget {
  const PictureViewer({super.key, required this.shots, required this.index});
  final List<Shot> shots;
  final int index;

  @override
  State<PictureViewer> createState() => _PictureViewerState();
}

class _PictureViewerState extends State<PictureViewer> {
  late final _pages = PageController(initialPage: widget.index);
  final _zoom = TransformationController();
  late int _index = widget.index;
  bool _zoomed = false;
  double _drag = 0;

  @override
  void dispose() {
    _pages.dispose();
    _zoom.dispose();
    super.dispose();
  }

  /// The whole file of the picture in view, to the system's sheet.
  Future<void> _share(BuildContext context, WidgetRef ref) async {
    final shot = widget.shots[_index];
    final provider = shot.picture.hasThumb
        ? _fullPictureProvider(shot.request(thumb: false))
        : taskImageProvider(shot.request(thumb: false));
    final held = ref.listenManual(provider, (_, _) {});
    try {
      final file = await ref.read(provider.future);
      if (!context.mounted) return;
      await shareBytes(context, shot.picture.name!, file.mime, file.bytes);
    } on Object {
      if (!context.mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(
            context.l10n.mobile_chat_file_failed(shot.picture.name!),
          ),
        ),
      );
    } finally {
      held.close();
    }
  }

  /// Where you are among the pictures, and the way out.
  Widget _bar(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    return Padding(
      padding: const EdgeInsets.fromLTRB(Space.lg, 0, Space.xs, 0),
      child: Row(
        children: [
          Expanded(
            child: Text(
              l.mobile_crew_activity_picture_position(
                _index + 1,
                widget.shots.length,
              ),
              style: Theme.of(context).textTheme.bodyMedium!
                  .copyWith(color: c.muted),
            ),
          ),
          Consumer(
            builder: (context, ref, _) => IconButton(
              tooltip: l.mobile_chat_picture_share,
              icon: const Icon(Icons.ios_share_rounded),
              onPressed: () => _share(context, ref),
            ),
          ),
          IconButton(
            tooltip: l.common_action_close,
            icon: const Icon(Icons.close_rounded),
            onPressed: () => Navigator.of(context).pop(),
          ),
        ],
      ),
    );
  }

  /// Zoomed, a finger moves the picture: only a picture at rest is swiped or pulled away.
  Widget _pictures(BuildContext context) => GestureDetector(
    onVerticalDragUpdate: _zoomed
        ? null
        : (d) => setState(() => _drag = math.max(0, _drag + d.delta.dy)),
    onVerticalDragEnd: _zoomed
        ? null
        : (d) {
            if (_drag > 120 || (d.primaryVelocity ?? 0) > 700) {
              Navigator.of(context).pop();
            } else {
              setState(() => _drag = 0);
            }
          },
    child: Transform.translate(
      offset: Offset(0, _drag),
      child: PageView.builder(
        controller: _pages,
        physics: _zoomed
            ? const NeverScrollableScrollPhysics()
            : const PageScrollPhysics(),
        itemCount: widget.shots.length,
        onPageChanged: (i) => setState(() {
          _index = i;
          _zoom.value = Matrix4.identity();
          _zoomed = false;
        }),
        itemBuilder: (_, i) => InteractiveViewer(
          transformationController: i == _index ? _zoom : null,
          minScale: 1,
          maxScale: 8,
          panEnabled: _zoomed,
          onInteractionEnd: (_) {
            final zoomed = _zoom.value.getMaxScaleOnAxis() > 1.01;
            if (zoomed != _zoomed) {
              setState(() => _zoomed = zoomed);
            }
          },
          child: _FullPicture(shot: widget.shots[i]),
        ),
      ),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final shot = widget.shots[_index];
    final caption = pictureCaption(context, shot);
    return Scaffold(
      backgroundColor: c.ground,
      body: SafeArea(
        child: Column(
          children: [
            _bar(context),
            Expanded(child: _pictures(context)),
            Padding(
              padding: const EdgeInsets.all(Space.md),
              child: Text(
                caption,
                textAlign: TextAlign.center,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(color: c.text),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// The whole file, asked for only while the view is open.
final _fullPictureProvider = FutureProvider.autoDispose
    .family<LoadedImage, (MacDevice, String, String, String)>((ref, arg) async {
      final (device, crewmateId, taskId, name) = arg;
      final mux = await requireMux(ref, device);
      return fetchAttachment(
        mux.call,
        crewmateId: crewmateId,
        taskId: taskId,
        name: name,
        maxBytes: maxPictureBytes,
      );
    }, retry: (_, _) => null);

class _FullPicture extends ConsumerWidget {
  const _FullPicture({required this.shot});
  final Shot shot;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final p = shot.picture;
    // A capture has one file: the thread already holds it.
    final full = p.hasThumb
        ? ref.watch(_fullPictureProvider(shot.request(thumb: false)))
        : ref.watch(taskImageProvider(shot.request(thumb: false)));
    final thumb = p.hasThumb
        ? ref.watch(taskImageProvider(shot.request(thumb: true))).value
        : null;
    final image = full.value ?? thumb;
    // hostd drops old full files to save space and keeps their thumbnails.
    final error = full.hasError && !full.isLoading ? full.error : null;
    final note = error == null
        ? (full.hasValue ? null : l.mobile_crew_activity_picture_loading)
        : p.hasThumb && error is! AttachmentDenied
        ? l.mobile_crew_activity_picture_removed
        : _failure(l, error);
    final label = pictureSubject(p) ?? l.mobile_crew_activity_picture;
    return Column(
      children: [
        Expanded(
          child: image == null
              ? const SizedBox.expand()
              : Semantics(
                  image: true,
                  label: label,
                  child: Image.memory(
                    image.bytes,
                    fit: BoxFit.contain,
                    width: double.infinity,
                    gaplessPlayback: true,
                    errorBuilder: (_, _, _) => Center(
                      child: Text(l.mobile_crew_activity_picture_broken),
                    ),
                  ),
                ),
        ),
        if (note != null)
          Padding(
            padding: const EdgeInsets.all(Space.sm),
            child: Text(
              note,
              textAlign: TextAlign.center,
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.muted),
            ),
          ),
      ],
    );
  }
}
