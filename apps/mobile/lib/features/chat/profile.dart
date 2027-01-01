/// A chat's profile (name, look, instructions) and "Make it a crewmate".
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/chat_wire.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/features/chat/look_picker.dart';

/// The longest instructions hostd keeps (`chat_profile`).
const maxInstructions = 8 * 1024;

/// Edits the profile, or with [crewmate] makes a crewmate of the chat. Pops true once the computer took it; a
/// made crewmate pops its id.
Future<String?> showChatProfile(
  BuildContext context, {
  required MacDevice device,
  required String conversation,
  required ChatProfile profile,
  bool crewmate = false,
}) => showModalBottomSheet<String>(
  context: context,
  isScrollControlled: true,
  showDragHandle: true,
  backgroundColor: AtlasColors.of(context).overlay,
  builder: (_) => _Profile(device, conversation, profile, crewmate),
);

class _Profile extends ConsumerStatefulWidget {
  const _Profile(this.device, this.conversation, this.profile, this.crewmate);
  final MacDevice device;
  final String conversation;
  final ChatProfile profile;
  final bool crewmate;

  @override
  ConsumerState<_Profile> createState() => _ProfileState();
}

class _ProfileState extends ConsumerState<_Profile> {
  late final _name = TextEditingController(text: widget.profile.name);
  late final _words = TextEditingController(
    text: widget.crewmate ? '' : widget.profile.instructions,
  );
  late Map<String, dynamic>? _look = widget.profile.look;
  bool _busy = false;
  Object? _error;

  @override
  void dispose() {
    _name.dispose();
    _words.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    final name = _name.text.trim();
    final words = _words.text.trim();
    Object? failure;
    var result = 'saved';
    try {
      final mux = await requireMuxOf(ref, widget.device);
      final reply = widget.crewmate
          ? await mux.call('chat_to_crewmate', {
              'conversation': widget.conversation,
              'name': name,
              if (words.isNotEmpty) 'role': words,
              'look': ?_look,
            })
          : await mux.call('chat_profile', {
              'conversation': widget.conversation,
              'name': name,
              'instructions': words,
              'look': ?_look,
            });
      if (reply['ok'] != true) {
        failure = HostRefusal.fromReply(reply, computer: true);
      } else if (widget.crewmate) {
        final made = (reply['data'] as Map)['crewmate'];
        result = made is Map ? '${made['id']}' : '$made';
      }
    } on DeviceUnavailable catch (e) {
      failure = e.message;
    }
    if (!mounted) return;
    if (failure == null) return Navigator.of(context).pop(result);
    setState(() {
      _busy = false;
      _error = failure;
    });
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    return Padding(
      padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
      child: SafeArea(
        child: SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(Space.lg, 0, Space.lg, Space.lg),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(
                widget.crewmate
                    ? l.mobile_chat_make_crewmate
                    : l.mobile_chat_profile_title,
                style: Theme.of(context).textTheme.titleLarge,
              ),
              if (widget.crewmate)
                Padding(
                  padding: const EdgeInsets.only(top: Space.xs),
                  child: Text(
                    l.mobile_chat_make_crewmate_what,
                    style: Theme.of(context).textTheme.bodySmall!
                        .copyWith(color: c.muted),
                  ),
                ),
              const SizedBox(height: Space.md),
              TextField(
                controller: _name,
                textCapitalization: TextCapitalization.words,
                decoration: InputDecoration(
                  labelText: l.mobile_chat_profile_name,
                ),
                onChanged: (_) => setState(() {}),
              ),
              const SizedBox(height: Space.md),
              LookPicker(
                seed: widget.conversation,
                look: _look,
                onChanged: (look) => setState(() => _look = look),
              ),
              const SizedBox(height: Space.md),
              TextField(
                controller: _words,
                minLines: 3,
                maxLines: 8,
                maxLength: maxInstructions,
                textCapitalization: TextCapitalization.sentences,
                decoration: InputDecoration(
                  labelText: widget.crewmate
                      ? l.mobile_chat_profile_role
                      : l.mobile_chat_profile_instructions,
                ),
              ),
              if (_error != null) ProblemLine(_error!),
              const SizedBox(height: Space.sm),
              FilledButton(
                onPressed:
                    _busy || (widget.crewmate && _name.text.trim().isEmpty)
                    ? null
                    : _save,
                child: Text(
                  widget.crewmate
                      ? l.mobile_chat_make_crewmate
                      : l.common_action_save,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
