/// The profile's modal prompts. Each returns what the user decided and does nothing else:
/// the screen owns the calls to the crew server.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

/// Edits the one-line job description; null when cancelled.
Future<String?> askRole(BuildContext context, String current) async {
  final controller = TextEditingController(text: current);
  final result = await showDialog<String>(
    context: context,
    builder: (ctx) => AlertDialog(
      title: Text(
        context.l10n.mobile_crew_profile_crewmate_profile_screen_what_does,
      ),
      content: TextField(
        controller: controller,
        maxLines: 4,
        autofocus: true,
        decoration: InputDecoration(
          hintText: context
              .l10n
              .mobile_crew_new_new_crewmate_sheet_describe_what_crewmate_does,
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(ctx),
          child: Text(context.l10n.common_action_cancel),
        ),
        FilledButton(
          onPressed: () => Navigator.pop(ctx, controller.text.trim()),
          child: Text(context.l10n.common_action_save),
        ),
      ],
    ),
  );
  controller.dispose();
  return result;
}

/// The memory file in a full-screen editor; null when closed without saving.
Future<String?> editMemory(BuildContext context, String text) async {
  final controller = TextEditingController(text: text);
  final saved = await showDialog<String>(
    context: context,
    builder: (ctx) => Dialog.fullscreen(
      child: Scaffold(
        appBar: AppBar(
          title: Text(context.l10n.mobile_app_memory),
          leading: IconButton(
            icon: const Icon(Icons.close),
            onPressed: () => Navigator.pop(ctx),
          ),
          actions: [
            FilledButton(
              onPressed: () => Navigator.pop(ctx, controller.text),
              child: Text(context.l10n.common_action_save),
            ),
            const SizedBox(width: Space.md),
          ],
        ),
        body: Padding(
          padding: const EdgeInsets.all(Space.lg),
          child: TextField(
            controller: controller,
            maxLines: null,
            expands: true,
            decoration: InputDecoration(
              border: InputBorder.none,
              hintText: context
                  .l10n
                  .mobile_crew_profile_profile_dialogs_memory_contents,
            ),
          ),
        ),
      ),
    ),
  );
  controller.dispose();
  return saved;
}

Future<bool> confirmDeleteCrewmate(BuildContext context) => _confirm(
  context,
  title: context.l10n.mobile_crew_profile_profile_dialogs_delete_crewmate,
  message:
      context.l10n.mobile_crew_profile_profile_dialogs_will_permanently_remove,
  action: context.l10n.common_keys_delete,
);

/// Archiving stops a crewmate and refuses its tasks, so it asks first; pause and resume do not.
Future<bool> confirmArchiveCrewmate(BuildContext context, String name) {
  final l = context.l10n;
  return _confirm(
    context,
    title: l.mobile_crew_status_archive_title(name),
    message: l.mobile_crew_status_archive_body,
    action: l.mobile_crew_status_archive,
  );
}

Future<bool> confirmRemoveAutomation(BuildContext context, String what) =>
    _confirm(
      context,
      title: context.l10n.mobile_crew_profile_profile_dialogs_remove_automation,
      message: context.l10n.mobile_crew_profile_profile_dialogs_remove(what),
      action: context.l10n.common_action_remove,
    );

Future<bool> confirmRemoveRoutine(BuildContext context, String what) =>
    _confirm(
      context,
      title: context.l10n.mobile_crew_profile_profile_dialogs_remove_routine,
      message: context.l10n.mobile_crew_profile_profile_dialogs_remove(what),
      action: context.l10n.common_action_remove,
    );

Future<bool> _confirm(
  BuildContext context, {
  required String title,
  required String message,
  required String action,
}) async {
  final confirmed = await showDialog<bool>(
    context: context,
    builder: (ctx) => AlertDialog(
      title: Text(title),
      content: Text(message),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(ctx, false),
          child: Text(ctx.l10n.common_action_cancel),
        ),
        TextButton(
          onPressed: () => Navigator.pop(ctx, true),
          style: TextButton.styleFrom(
            foregroundColor: AtlasColors.of(ctx).error,
          ),
          child: Text(action),
        ),
      ],
    ),
  );
  return confirmed == true;
}
