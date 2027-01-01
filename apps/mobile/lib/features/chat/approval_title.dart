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
    'bash' ||
    'shell' ||
    'exec_command' => _command(l, '${map['command'] ?? ''}'),
    'exitplanmode' => l.mobile_chat_approve_plan,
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

/// A command that pushes or deletes says so. Only a plain one: with anything that chains, redirects or expands,
/// what it does cannot be told from its first words, and it is just a command to run.
String _command(AppLocalizations l, String command) {
  final run = l.mobile_chat_approve_run;
  if (command.contains(RegExp(r'''[;&|<>$`\\\n(){}*?"']'''))) return run;
  final words = command.trim().split(RegExp(r'\s+'));
  if (words.length > 1 && words[0] == 'git' && words[1] == 'push') {
    return _push(l, words.sublist(2)) ?? run;
  }
  if (words.first == 'rm') return _delete(l, words.sublist(1)) ?? run;
  return run;
}

const _quiet = {
  '-u',
  '--set-upstream',
  '-v',
  '--verbose',
  '-q',
  '--quiet',
  '--no-verify',
  '--progress',
};

String? _push(AppLocalizations l, List<String> args) {
  var force = false;
  final at = <String>[];
  for (final a in args) {
    if (RegExp(r'^(-f|--force|--force-with-lease(=.*)?)$').hasMatch(a)) {
      force = true;
    } else if (!a.startsWith('-')) {
      at.add(a);
    } else if (!_quiet.contains(a)) {
      // Deleting, mirroring, every branch or tags: not "a push of a branch".
      return null;
    }
  }
  if (at.length > 2) return null;
  String? branch;
  if (at.length == 2) {
    var spec = at[1];
    if (spec.startsWith('+')) {
      force = true;
      spec = spec.substring(1);
    }
    final parts = spec.split(':');
    // `:name` deletes the remote branch.
    if (parts.length > 2 || parts.first.isEmpty || parts.last.isEmpty) {
      return null;
    }
    branch = parts.length == 2
        ? parts[1]
        : parts[0] == 'HEAD'
        ? null
        : parts[0];
  }
  final remote = at.firstOrNull;
  if (remote != null && branch != null) {
    return force
        ? l.mobile_chat_approve_force_branch(branch, remote)
        : l.mobile_chat_approve_push_branch(branch, remote);
  }
  if (remote != null) {
    return force
        ? l.mobile_chat_approve_force_to(remote)
        : l.mobile_chat_approve_push_to(remote);
  }
  return force ? l.mobile_chat_approve_force : l.mobile_chat_approve_push;
}

String? _delete(AppLocalizations l, List<String> args) {
  var recursive = false;
  final paths = <String>[];
  for (final a in args) {
    if (RegExp(r'^(-[rRfvid]+|--recursive|--force|--verbose)$').hasMatch(a)) {
      recursive |= RegExp(r'^-[^-]*[rR]|^--recursive$').hasMatch(a);
    } else if (a.startsWith('-')) {
      return null;
    } else {
      paths.add(a);
    }
  }
  if (paths.isEmpty) return null;
  if (paths.length > 1) return l.mobile_chat_approve_delete_many(paths.length);
  return recursive
      ? l.mobile_chat_approve_delete_all(paths.first)
      : l.mobile_chat_approve_delete(paths.first);
}
