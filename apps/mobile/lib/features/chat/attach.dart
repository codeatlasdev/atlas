/// Putting pictures and files into a message: where they come from, what is accepted and why not.
library;

import 'dart:io';
import 'dart:typed_data';

import 'package:material_ui/material_ui.dart';
import 'package:file_selector/file_selector.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:pasteboard/pasteboard.dart';

import 'package:atlas_mobile/core/protocol/image_rules.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/chat/outbox.dart';
import 'package:atlas_mobile/features/crew/chat/attachments.dart';

/// The largest file a chat takes (`chat_file_put`).
const maxFileBytes = 50 * 1024 * 1024;

/// Files and pictures of one message.
const maxFiles = 8;

/// A file the system picker handed over: its bytes, or where they are.
class PickedFile {
  const PickedFile(this.name, {this.path, this.bytes, required this.size});
  final String name;
  final String? path;
  final Uint8List? bytes;
  final int size;
}

/// The files app and the clipboard. Behind a port because both open system UI; tests replace it.
class AttachPort {
  const AttachPort();

  Future<List<PickedFile>> files() async => [
    for (final f in await openFiles())
      PickedFile(
        f.name,
        path: f.path.isEmpty ? null : f.path,
        bytes: f.path.isEmpty ? await f.readAsBytes() : null,
        size: await f.length(),
      ),
  ];

  /// The picture on the clipboard; null when it holds none.
  Future<Uint8List?> pasteImage() => Pasteboard.image;
}

final attachPortProvider = Provider<AttachPort>((ref) => const AttachPort());

enum AttachSource { camera, gallery, files, paste }

/// Asks where it comes from. Null when the sheet is dismissed. A limit is said when something is over it.
Future<AttachSource?> askAttachSource(
  BuildContext context, {
  required bool photos,
  required bool files,
  String? note,
  List<(IconData, String, VoidCallback)> more = const [],
}) {
  final l = context.l10n;
  return showModalBottomSheet<AttachSource>(
    context: context,
    isScrollControlled: true,
    backgroundColor: AtlasColors.of(context).overlay,
    builder: (ctx) {
      ListTile tile(IconData icon, String title, AttachSource source) =>
          ListTile(
            leading: Icon(icon),
            title: Text(title),
            onTap: () => Navigator.of(ctx).pop(source),
          );
      return SafeArea(
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              if (note != null && (photos || files))
                Padding(
                  padding: const EdgeInsets.fromLTRB(
                    Space.lg,
                    Space.md,
                    Space.lg,
                    0,
                  ),
                  child: Text(
                    note,
                    style: Theme.of(ctx).textTheme.bodySmall!
                        .copyWith(color: AtlasColors.of(ctx).muted),
                  ),
                ),
              if (photos) ...[
                tile(
                  Icons.photo_camera_outlined,
                  l.mobile_crew_chat_photo_take,
                  AttachSource.camera,
                ),
                tile(
                  Icons.photo_library_outlined,
                  l.mobile_crew_chat_photo_library,
                  AttachSource.gallery,
                ),
                tile(
                  Icons.content_paste_rounded,
                  l.mobile_chat_attach_paste,
                  AttachSource.paste,
                ),
              ],
              if (files)
                tile(
                  Icons.insert_drive_file_outlined,
                  l.mobile_chat_attach_file,
                  AttachSource.files,
                ),
              for (final (icon, title, run) in more)
                ListTile(
                  leading: Icon(icon),
                  title: Text(title),
                  onTap: () {
                    Navigator.of(ctx).pop();
                    run();
                  },
                ),
            ],
          ),
        ),
      );
    },
  );
}

/// Takes pictures and files into [held], keeping a copy of each; returns the line to show for what was refused.
class AttachIntake {
  AttachIntake(
    this.l,
    this.outbox,
    this.held, {
    required this.maxPictures,
    this.maxPictureBytes = maxImageBytes,
    this.maxBytes = maxFileBytes,
    this.max = maxFiles,
    this.noFiles,
  });
  final int maxBytes;
  final int maxPictureBytes;
  final int max;

  /// Why a file that is not a picture is refused here; null where it is taken.
  final String? noFiles;
  final AppLocalizations l;
  final Outbox outbox;
  final List<Attachment> held;
  final int maxPictures;
  final errors = <String>[];

  String? get error => errors.isEmpty ? null : errors.join('\n');

  void pictures(List<PickedImage> picked) {
    for (final p in picked) {
      _picture(p.name, p.bytes);
    }
  }

  void _picture(String name, Uint8List bytes) {
    final shown = name.isEmpty ? l.mobile_crew_chat_attachments_image : name;
    if (held.where((a) => a.image).length >= maxPictures) {
      errors.add(
        l.mobile_crew_chat_attachments_task_takes_at_most(maxPictures, shown),
      );
      return;
    }
    if (bytes.length > maxPictureBytes) {
      errors.add(
        l.mobile_crew_chat_attachments_over_mib(
          shown,
          maxPictureBytes ~/ (1024 * 1024),
        ),
      );
      return;
    }
    final mime = sniffImage(bytes);
    if (mime == null) {
      errors.add(l.mobile_crew_chat_attachments_not_png_jpeg_webp(shown));
      return;
    }
    held.add(
      outbox.keep(
        name: name.isEmpty
            ? 'photo-${DateTime.now().millisecondsSinceEpoch}-${held.length}.${imageExt[mime]}'
            : name,
        mime: mime,
        image: true,
        bytes: bytes,
      ),
    );
  }

  /// A file from the files app. A picture the engine can be shown is taken as one.
  void files(List<PickedFile> picked) {
    for (final f in picked) {
      if (held.length >= max) {
        errors.add(l.mobile_chat_attach_too_many(max, f.name));
        continue;
      }
      if (RegExp(r'\.(heic|heif)$', caseSensitive: false).hasMatch(f.name)) {
        errors.add(l.mobile_chat_attach_heic(f.name));
        continue;
      }
      if (f.size > maxBytes) {
        errors.add(
          l.mobile_crew_chat_attachments_over_mib(
            f.name,
            maxBytes ~/ (1024 * 1024),
          ),
        );
        continue;
      }
      if (f.size == 0) {
        errors.add(l.mobile_chat_attach_empty(f.name));
        continue;
      }
      if (f.size <= maxPictureBytes &&
          RegExp(
            r'\.(png|jpe?g|gif|webp)$',
            caseSensitive: false,
          ).hasMatch(f.name)) {
        final bytes = f.bytes ?? File(f.path!).readAsBytesSync();
        if (sniffImage(bytes) != null) {
          _picture(f.name, bytes);
          continue;
        }
      }
      if (noFiles case final why?) {
        errors.add(why);
        continue;
      }
      held.add(
        outbox.keep(
          name: f.name,
          mime: 'application/octet-stream',
          image: false,
          bytes: f.bytes,
          from: f.path,
        ),
      );
    }
  }
}
