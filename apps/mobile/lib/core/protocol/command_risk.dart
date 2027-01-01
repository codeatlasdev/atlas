/// What in a command line cannot be taken back or reaches outside, wherever in the line it stands: the phone's copy
/// of the desktop's `lib/chat/risk.ts` and `yes.ts`, with the same test table. It warns, it never clears. Pure.
library;

/// The gravest first.
enum Risk { force, delete, discard, download, admin, push }

/// The commands of a line: cut at what chains them, outside quotes.
List<({String text, bool piped})> _parts(String line) {
  final out = <({String text, bool piped})>[];
  var quote = '';
  var text = StringBuffer();
  var piped = false;
  void cut() {
    if ('$text'.trim().isNotEmpty) out.add((text: '$text', piped: piped));
  }

  for (var i = 0; i < line.length; i++) {
    final c = line[i];
    if (c == r'\' && quote != "'") {
      text.write(c);
      if (++i < line.length) text.write(line[i]);
      continue;
    }
    if (quote.isNotEmpty) {
      if (c == quote) quote = '';
    } else if (c == "'" || c == '"') {
      quote = c;
    } else if (';&|\n(){}`'.contains(c)) {
      // A group or a substitution holds commands too.
      cut();
      piped =
          c == '|' &&
          (i == 0 || line[i - 1] != '|') &&
          (i + 1 >= line.length || line[i + 1] != '|');
      text = StringBuffer();
      continue;
    }
    text.write(c);
  }
  cut();
  return out;
}

/// The words of a command line, or null when it is anything but plain words.
List<String>? _shellWords(String command) {
  const special = r'&;|<>()$`*?[{}!';
  final words = <String>[];
  var cur = '';
  var inWord = false;
  for (var i = 0; i < command.length; i++) {
    final c = command[i];
    if (c == '\n' || c == '\r') return null;
    if (c == ' ' || c == '\t') {
      if (inWord) words.add(cur);
      cur = '';
      inWord = false;
    } else if (c == "'") {
      final end = command.indexOf("'", i + 1);
      if (end < 0) return null;
      cur += command.substring(i + 1, end);
      inWord = true;
      i = end;
    } else if (c == '"') {
      var j = i + 1;
      for (; j < command.length && command[j] != '"'; j++) {
        if (r'$`\!'.contains(command[j])) return null;
        cur += command[j];
      }
      if (j >= command.length) return null;
      inWord = true;
      i = j;
    } else if (c == r'\') {
      if (i + 1 >= command.length || command[i + 1] == '\n') return null;
      cur += command[++i];
      inWord = true;
    } else if (special.contains(c) || !inWord && (c == '~' || c == '#')) {
      return null;
    } else {
      cur += c;
      inWord = true;
    }
  }
  if (inWord) words.add(cur);
  return words;
}

const _shells = {
  'sh',
  'bash',
  'zsh',
  'fish',
  'python',
  'python3',
  'node',
  'perl',
  'ruby',
};
const _gitValue = {'-C', '-c', '--git-dir', '--work-tree'};
final _prefix = RegExp(
  r'^(\w+=.*|env|command|exec|nohup|time|then|do|else|xargs)$',
);

List<Risk> _ofWords(List<String> words, bool piped, bool fetched) {
  final out = <Risk>[];
  final w = [...words];
  while (w.isNotEmpty && _prefix.hasMatch(w.first)) {
    w.removeAt(0);
  }
  if (w.firstOrNull == 'sudo' || w.firstOrNull == 'doas') {
    out.add(Risk.admin);
    w.removeAt(0);
    while (w.firstOrNull?.startsWith('-') ?? false) {
      w.removeAt(0);
    }
  }
  if (w.isEmpty) return out;
  final name = w.removeAt(0).split('/').last;
  bool has(String flag) => w.any(RegExp(flag).hasMatch);
  if (name == 'rm' || name == 'rmdir' || name == 'shred') out.add(Risk.delete);
  if (name == 'find') {
    for (var i = 0; i < w.length; i++) {
      if (w[i] == '-delete' ||
          w[i] == '-exec' && i + 1 < w.length && w[i + 1] == 'rm') {
        out.add(Risk.delete);
        break;
      }
    }
  }
  if (_shells.contains(name) && piped && fetched) out.add(Risk.download);
  if (name == 'git') {
    while (w.firstOrNull?.startsWith('-') ?? false) {
      final n = _gitValue.contains(w.first) ? 2 : 1;
      w.removeRange(0, n > w.length ? w.length : n);
    }
    final act = w.isEmpty ? null : w.removeAt(0);
    if (act == 'push') {
      out.add(Risk.push);
      if (has(
            r'^(-[a-z]*f[a-z]*|--force|--force-with-lease(=.*)?|--mirror)$',
          ) ||
          w.any((a) => a.startsWith('+'))) {
        out.add(Risk.force);
      }
      if (has(r'^(-d|--delete)$') || has(r'^:.')) out.add(Risk.delete);
    }
    if (act == 'reset' && has(r'^--hard$') ||
        act == 'clean' && has(r'^(-[a-zA-Z]*f[a-zA-Z]*|--force)$') ||
        act == 'checkout' && has(r'^(--|\.|-f|--force)$') ||
        act == 'restore' && !has(r'^--staged$') ||
        act == 'stash' && has(r'^(drop|clear)$')) {
      out.add(Risk.discard);
    }
  }
  return out;
}

List<Risk> risksOf(String command) {
  final found = <Risk>{};
  var fetched = false;
  for (final (:text, :piped) in _parts(command)) {
    // Words that expand are still words: what stands first says what runs.
    final words = _shellWords(text.trim()) ?? text.trim().split(RegExp(r'\s+'));
    found.addAll(_ofWords(words, piped, fetched));
    final first = words.firstOrNull?.split('/').last;
    fetched = first == 'curl' || first == 'wget' || piped && fetched;
  }
  return [
    for (final r in Risk.values)
      if (found.contains(r)) r,
  ];
}

/// What is read on its card, never allowed by a word: everything but an ordinary push.
bool graveCommand(String command) =>
    risksOf(command).any((r) => r != Risk.push);

/// `yes`: nothing but a yes. `maybe`: begins as one and says more ("yes, but…").
enum Yes { yes, maybe }

final _yes = RegExp(
  r'^(y|yes|yep|yeah|ok|okay|sure|allow|approve|approved|go|go ahead|do it|sim|s|isso|pode|pode ir|pode sim|manda|manda ver|permitir|permito|aprovar|aprovado|autorizo|claro|beleza|blz|👍|✅)$',
  unicode: true,
);
final _begins = RegExp(r'^(yes|yep|yeah|ok|okay|sure|sim|pode|claro|beleza)$');

/// Whether words written under a held call are a yes, which must never be sent as the reason of a no.
Yes? readsAsYes(String text) {
  final said = text.trim().toLowerCase().replaceFirst(RegExp(r'[.!,\s]+$'), '');
  if (_yes.hasMatch(said)) return Yes.yes;
  final words = said
      .split(RegExp(r'[,.;:!\n]|\s+'))
      .where((w) => w.isNotEmpty)
      .toList();
  return words.length > 1 && _begins.hasMatch(words.first) ? Yes.maybe : null;
}
