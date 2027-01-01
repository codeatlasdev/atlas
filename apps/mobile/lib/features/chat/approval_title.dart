import 'package:atlas_mobile/core/ui/l10n.dart';

/// What a held call asks, in the desktop's words by kind: never the tool's own name where the kind is known.
String approvalTitle(AppLocalizations l, String? tool, Object? input) {
  if (tool == null || tool.isEmpty) {
    return l.mobile_crew_approval_wants_to_run_unknown;
  }
  final map = input is Map ? input : const {};
  final path = '${map['file_path'] ?? map['path'] ?? ''}';
  final file = path.split('/').lastWhere((s) => s.isNotEmpty, orElse: () => '');
  final host = Uri.tryParse('${map['url'] ?? ''}')?.host ?? '';
  return switch (tool.toLowerCase()) {
    'bash' || 'shell' || 'exec_command' => l.mobile_chat_approve_run,
    'read' when file.isNotEmpty => l.mobile_chat_approve_read(file),
    'edit' ||
    'multiedit' ||
    'notebookedit' when file.isNotEmpty => l.mobile_chat_approve_edit(file),
    'write' when file.isNotEmpty => l.mobile_chat_approve_write(file),
    'webfetch' ||
    'web_fetch' ||
    'fetch' when host.isNotEmpty => l.mobile_chat_approve_web(host),
    _ => l.mobile_chat_approve_tool(tool),
  };
}
