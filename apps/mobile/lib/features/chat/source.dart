/// What the one chat screen needs from a conversation, whoever holds it: a chat of the computer, an agent in a
/// terminal or a crewmate. A source says what is there and what can be done; the screen draws it.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/protocol/image_rules.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/features/chat/outbox.dart';

/// One thing of the thread. [build] runs only when it comes near the screen.
class ThreadEntry {
  const ThreadEntry(this.key, this.build, {this.at});
  final Object key;
  final WidgetBuilder build;

  /// When it was said, in seconds since the epoch: the thread writes a date where the day changes.
  final int? at;
}

/// One line of the chat's "..." menu; [onTap] null greys it out.
class ChatMenu {
  const ChatMenu(this.icon, this.label, this.onTap);
  final IconData icon;
  final String label;
  final VoidCallback? onTap;
}

/// What the composer offers. A thing the conversation cannot do is not drawn.
class ComposerSpec {
  const ComposerSpec({
    this.shown = true,
    this.autofocus = false,
    this.enabled = true,
    this.hint,
    this.photos = false,
    this.files = false,
    this.noAttach,
    this.noFiles,
    this.chipNote,
    this.maxFileBytes = 50 * 1024 * 1024,
    this.maxFiles = 8,
    this.model,
    this.onModel,
    this.onAnswer,
    this.maxPictures = 8,
    this.maxPictureBytes = maxImageBytes,
    this.share = .5,
    this.steer = false,
    this.onStop,
    this.stopping = false,
    this.onCommands,
    this.voice = false,
    this.readOnlySwitch = false,
    this.focus,
    this.note,
  });

  /// False where nothing can ever be written: no composer at all.
  final bool shown;

  /// An empty chat: the keyboard is up already.
  final bool autofocus;
  final bool enabled;

  /// The line in the empty field; null for the usual one.
  final String? hint;

  /// Pictures (library, camera, paste) and any file.
  final bool photos;
  final bool files;
  final int maxPictures;

  final int maxPictureBytes;

  /// The most of the screen's body the composer takes before it scrolls.
  final double share;

  /// Why nothing can be attached here, said as soon as a source is picked.
  final String? noAttach;

  /// Why a file that is not a picture cannot be attached here, said when it is picked.
  final String? noFiles;

  /// Said on each attachment: how it reaches the agent when that is not as itself.
  final String? chipNote;
  final int maxFileBytes;

  /// Pictures and files of one message.
  final int maxFiles;

  /// The model in use, and what opens the choice of model, effort and permissions.
  final String? model;
  final VoidCallback? onModel;

  /// A question waits: what is written answers it. False: it did not go, and the words stay.
  final Future<bool> Function(String text)? onAnswer;

  /// A message written now joins the running turn, and the button says so.
  final bool steer;

  /// A turn runs and can be stopped.
  final VoidCallback? onStop;
  final bool stopping;

  /// Opens the `/` commands.
  final VoidCallback? onCommands;
  final bool voice;
  final bool readOnlySwitch;
  final FocusNode? focus;

  /// A line above the field: why something is off here.
  final String? note;
}

/// The conversation as it is drawn now.
class ChatModel {
  const ChatModel({
    required this.title,
    required this.composer,
    this.subtitle,
    this.avatar,
    this.onTitle,
    this.titleSemantics,
    this.menu = const [],
    this.working,
    this.needs,
    this.tint,
    this.below,
    this.entries = const [],
    this.older = false,
    this.firstHeld = 0,
    this.onOlder,
    this.loading = false,
    this.error,
    this.empty,
    this.onRefresh,
    this.banner,
    this.footer = const [],
    this.asking = false,
    this.refusal,
    this.canPop = true,
    this.onBack,
    this.onSwipe,
    this.onTouch,
    this.fromTop = false,
    this.thread = '',
  });

  final String title;
  final ComposerSpec composer;
  final String? subtitle;
  final Widget? avatar;

  /// A tap on the name: the profile, or the other agents.
  final VoidCallback? onTitle;
  final String? titleSemantics;
  final List<ChatMenu> menu;

  /// While it works: what it does now, asked again every second. The one line under its name.
  final String Function(AppLocalizations l)? working;

  /// It waits for the person: said in the pill instead of what it does.
  final String? needs;

  /// Its colour: what the person says to it is drawn in it.
  final Color? tint;

  /// A row under the header (mode, read aloud).
  final Widget? below;

  /// Oldest first.
  final List<ThreadEntry> entries;

  /// There are earlier messages than these; [onOlder] reads them, null when they cannot be.
  final bool older;

  /// Where the first entry sits in the whole conversation: lower than before means older ones arrived.
  final int firstHeld;
  final VoidCallback? onOlder;
  final bool loading;

  /// Why there is nothing to show.
  final Widget? error;

  /// Loaded and nothing was said.
  final Widget? empty;
  final Future<void> Function()? onRefresh;

  /// Under the header, over the thread: how old the screen is, strips. It keeps itself inside its share of
  /// [bodyHeight].
  final Widget Function(double bodyHeight)? banner;

  /// Between the thread and the composer: what waits for the person, the queue, who works.
  final List<Widget> footer;

  /// The footer holds a card to answer: it gets more room and is read from its top.
  final bool asking;

  /// Words a refusal of this conversation has better than hostd's.
  final Object? Function(HostRefusal refusal)? refusal;

  /// Back goes up inside the conversation first (a helper shown here).
  final bool canPop;
  final VoidCallback? onBack;
  final void Function(double velocity)? onSwipe;

  /// A finger anywhere on the screen.
  final VoidCallback? onTouch;

  /// A thread shorter than the room starts under the header.
  final bool fromTop;

  /// Which conversation the entries are of: another one starts at its end.
  final String thread;
}

abstract class ChatSource extends ChangeNotifier {
  MacDevice get device;
  ChatKey get key;

  /// Called once, with the screen's `ref`, before the first [watch].
  void start(WidgetRef ref) {}

  /// The conversation as it is now; watches what it is made of.
  ChatModel watch(BuildContext context, WidgetRef ref);

  /// The message the screen is about to send, with what this conversation adds to it.
  Outgoing prepare(Outgoing message) => message;

  /// The composer's words changed.
  void typed(String text) {}

  /// The screen is going away, while `ref` can still be read.
  void leave() {}
}
