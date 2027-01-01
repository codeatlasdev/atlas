/// An opened picture or file: the whole of it, zoomed by pinch, and handed to the system to share or save.
library;

import 'dart:convert';
import 'dart:typed_data';

import 'package:material_ui/material_ui.dart';
import 'package:share_plus/share_plus.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/markdown/atlas_markdown.dart';
import 'package:atlas_mobile/core/ui/route_page.dart';

/// The system's sheet for [bytes]: save to Files or Photos, or send on.
Future<void> shareBytes(
  BuildContext context,
  String name,
  String mime,
  Uint8List bytes,
) {
  // An iPad points its sheet at something.
  final box = context.findRenderObject() as RenderBox?;
  return SharePlus.instance.share(
    ShareParams(
      files: [XFile.fromData(bytes, mimeType: mime)],
      fileNameOverrides: [name],
      sharePositionOrigin: box == null
          ? null
          : box.localToGlobal(Offset.zero) & box.size,
    ),
  );
}

/// A file the computer sent: a picture and a text are read here, anything else goes to the share sheet.
Future<void> openFile(
  BuildContext context,
  String name,
  String mime,
  Uint8List bytes,
) async {
  if (mime.startsWith('image/')) {
    return openPicture(context, name: name, mime: mime, small: bytes);
  }
  final markdown = RegExp(
    r'\.(md|markdown)$',
    caseSensitive: false,
  ).hasMatch(name);
  String? text;
  // A zero byte is not text, whatever it decodes to.
  if (!bytes.contains(0)) {
    try {
      text = utf8.decode(bytes);
    } on FormatException {
      text = null;
    }
  }
  if (text == null) return shareBytes(context, name, mime, bytes);
  final shown = text;
  await pushScreen<void>(
    context,
    Builder(
      builder: (context) => Scaffold(
        appBar: AppBar(title: Text(name), actions: [_Share(name, mime, bytes)]),
        body: SafeArea(
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(Space.lg),
            child: markdown
                ? AtlasMarkdown(shown)
                : SelectableText(
                    shown,
                    style: Theme.of(context).textTheme.bodySmall!.copyWith(
                      fontFamily: monoFamily,
                      fontFamilyFallback: monoFallback,
                    ),
                  ),
          ),
        ),
      ),
    ),
    root: true,
  );
}

/// [small] is on screen at once; [full] is read behind it.
Future<void> openPicture(
  BuildContext context, {
  required String name,
  required Uint8List small,
  String mime = 'image/png',
  Future<({Uint8List bytes, String mime})?> Function()? full,
}) => pushScreen<void>(
  context,
  _Picture(name: name, mime: mime, small: small, full: full),
  root: true,
);

class _Share extends StatelessWidget {
  const _Share(this.name, this.mime, this.bytes);
  final String name;
  final String mime;
  final Uint8List bytes;

  @override
  Widget build(BuildContext context) => IconButton(
    tooltip: context.l10n.mobile_chat_picture_share,
    icon: const Icon(Icons.ios_share_rounded),
    onPressed: () => shareBytes(context, name, mime, bytes),
  );
}

class _Picture extends StatefulWidget {
  const _Picture({
    required this.name,
    required this.mime,
    required this.small,
    required this.full,
  });
  final String name;
  final String mime;
  final Uint8List small;
  final Future<({Uint8List bytes, String mime})?> Function()? full;

  @override
  State<_Picture> createState() => _PictureState();
}

class _PictureState extends State<_Picture> {
  late var _bytes = widget.small;
  late var _mime = widget.mime;
  late bool _reading = widget.full != null;
  bool _failed = false;

  @override
  void initState() {
    super.initState();
    widget.full?.call().then((got) {
      if (!mounted) return;
      setState(() {
        _reading = false;
        _failed = got == null;
        if (got != null) {
          _bytes = got.bytes;
          _mime = got.mime;
        }
      });
    });
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final extension = _mime.split('/').last;
    final name = widget.name.contains('.')
        ? widget.name
        : '${widget.name}.$extension';
    return Scaffold(
      backgroundColor: Colors.black,
      appBar: AppBar(
        title: Text(widget.name),
        // Only the whole picture is worth keeping.
        actions: [if (!_reading) _Share(name, _mime, _bytes)],
      ),
      body: SafeArea(
        child: Column(
          children: [
            if (_reading) const LinearProgressIndicator(),
            if (_failed)
              Padding(
                padding: const EdgeInsets.all(Space.md),
                child: Text(l.mobile_chat_picture_failed),
              ),
            Expanded(
              child: InteractiveViewer(
                maxScale: 8,
                child: Center(
                  child: Image.memory(_bytes, gaplessPlayback: true),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
