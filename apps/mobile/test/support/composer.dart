/// The composer on its own, with what a crewmate offers.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/features/chat/composer.dart';
import 'package:atlas_mobile/features/chat/outbox.dart';
import 'package:atlas_mobile/features/chat/source.dart';

const testChat = (kind: TargetKind.crew, node: 'demo', id: 'c1');

/// What one tap on Send handed over.
typedef Sent = ({
  String text,
  List<Attachment> files,
  bool dictated,
  bool readOnly,
});

Widget testComposer({
  required TextEditingController controller,
  void Function(Sent sent)? onSend,
  bool online = true,
  bool voice = false,
}) => ChatComposer(
  controller: controller,
  chat: testChat,
  online: online,
  spec: ComposerSpec(
    photos: true,
    maxPictures: 4,
    needsText: true,
    voice: voice,
    readOnlySwitch: true,
  ),
  onSend: (text, files, {required dictated, required readOnly}) => onSend?.call((
    text: text,
    files: files,
    dictated: dictated,
    readOnly: readOnly,
  )),
);
