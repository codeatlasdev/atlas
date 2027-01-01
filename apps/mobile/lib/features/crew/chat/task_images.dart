/// The images of a task as a row of thumbnails: the ones the owner sent (right-aligned under their prompt) and
/// the captures the agent took (left-aligned, on its card and under its reply). Each is fetched from the crew
/// server when it first shows (`taskImageProvider`) and tapped to see large. A fetch that fails says so on that
/// image only, with a retry: a phone without the `read` scope sees exactly this, never a broken thread.
library;

import 'package:atlas_mobile/features/chat/viewer.dart';
import 'package:atlas_mobile/features/crew/chat/attachments.dart'
    show LoadedImage;
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/run/crew_run_provider.dart';
import 'package:atlas_mobile/features/crew/run/run_pictures.dart';

/// [images] of task [taskId], as thumbnails. [alignEnd] puts them under the owner's bubble (right, indented
/// like it); otherwise they sit at the left, as on a card.
class TaskImageRow extends ConsumerWidget {
  const TaskImageRow({
    super.key,
    required this.images,
    required this.taskId,
    required this.device,
    required this.crewmateId,
    this.alignEnd = true,
    this.hideSaid = false,
  });

  /// Leaves out the images the task's run already draws in its steps.
  final bool hideSaid;

  final List<TaskAttachment> images;
  final String taskId;
  final MacDevice device;
  final String crewmateId;
  final bool alignEnd;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final said = hideSaid
        ? ref
              .watch(
                crewRunProvider(device).select(
                  (m) => [
                    for (final i in m[taskId]?.items ?? const <RunItem>[])
                      if (i is PictureItem) i.name,
                  ].join('\n'),
                ),
              )
              .split('\n')
              .toSet()
        : const <String>{};
    final shown = [
      for (final a in images)
        if (!said.contains(a.name)) a,
    ];
    if (shown.isEmpty) return const SizedBox.shrink();
    Shot shot(TaskAttachment a) => Shot(
      device: device,
      crewmateId: crewmateId,
      taskId: taskId,
      picture: PictureItem(name: a.name, alt: a.name),
    );
    return Padding(
      padding: EdgeInsets.only(top: Space.sm, left: alignEnd ? 64 : 0),
      child: Align(
        alignment: alignEnd ? Alignment.centerRight : Alignment.centerLeft,
        child: Wrap(
          spacing: 8,
          runSpacing: 8,
          alignment: alignEnd ? WrapAlignment.end : WrapAlignment.start,
          children: [
            for (final a in shown)
              if (!a.mime.startsWith('image/'))
                _TaskFile(
                  name: a.name,
                  request: (device, crewmateId, taskId, a.name),
                )
              else
                _TaskImage(
                  attachment: a,
                  request: (device, crewmateId, taskId, a.name),
                  onOpen: () => openShot(context, ref, [
                    for (final s in shown)
                      if (s.mime.startsWith('image/')) shot(s),
                  ], shot(a)),
                ),
          ],
        ),
      ),
    );
  }
}

/// A file sent with a task: read when pressed, then shown or handed on.
class _TaskFile extends ConsumerWidget {
  const _TaskFile({required this.name, required this.request});
  final String name;
  final (MacDevice, String, String, String) request;

  @override
  Widget build(BuildContext context, WidgetRef ref) => ActionChip(
    avatar: const Icon(Icons.insert_drive_file_outlined, size: 18),
    label: Text(name, overflow: TextOverflow.ellipsis),
    onPressed: () async {
      try {
        // Held while it is read: nothing else listens to it.
        final held = ref.listenManual(taskImageProvider(request), (_, _) {});
        final LoadedImage file;
        try {
          file = await ref.read(taskImageProvider(request).future);
        } finally {
          held.close();
        }
        if (!context.mounted) return;
        await openFile(context, name, file.mime, file.bytes);
      } on Object {
        ref.invalidate(taskImageProvider(request));
        if (!context.mounted) return;
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text(context.l10n.mobile_chat_file_failed(name))),
        );
      }
    },
  );
}

class _TaskImage extends ConsumerWidget {
  const _TaskImage({
    required this.attachment,
    required this.request,
    required this.onOpen,
  });
  final VoidCallback onOpen;
  final TaskAttachment attachment;
  final (MacDevice, String, String, String) request;
  static const double side = 112;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = AtlasColors.of(context);
    final image = ref.watch(taskImageProvider(request));
    Widget frame(Widget child) => ClipRRect(
      borderRadius: BorderRadius.circular(14),
      child: SizedBox.square(dimension: side, child: child),
    );
    return image.when(
      loading: () => Semantics(
        container: true,
        label: context.l10n.mobile_crew_chat_image_loading(attachment.name),
        child: frame(
          ColoredBox(
            color: c.overlay,
            child: Center(
              child: SizedBox.square(
                dimension: 20,
                child: CircularProgressIndicator(
                  strokeWidth: 2,
                  color: c.faint,
                ),
              ),
            ),
          ),
        ),
      ),
      error: (e, _) => Semantics(
        container: true,
        button: true,
        label: context.l10n.mobile_crew_chat_task_images_could_not_loaded_tap(
          attachment.name,
        ),
        child: GestureDetector(
          onTap: () => ref.invalidate(taskImageProvider(request)),
          child: frame(
            ColoredBox(
              color: c.overlay,
              child: Column(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  Icon(Icons.refresh_rounded, color: c.faint),
                  const SizedBox(height: Space.xs),
                  ExcludeSemantics(
                    child: Text(
                      context.l10n.mobile_crew_chat_image_retry,
                      style: Theme.of(context).textTheme.labelSmall!
                          .copyWith(color: c.muted),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
      data: (img) => Semantics(
        container: true,
        button: true,
        image: true,
        label: attachment.name,
        child: GestureDetector(
          onTap: onOpen,
          child: frame(
            Image.memory(
              img.bytes,
              fit: BoxFit.cover,
              errorBuilder: (_, _, _) => ColoredBox(
                color: c.overlay,
                child: Icon(Icons.broken_image_outlined, color: c.faint),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
