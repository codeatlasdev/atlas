/// The marks agents write beyond Markdown: a few HTML tags without attributes, `<details>` folds, tagged blocks
/// (`<completion-audit>`) and math. Agent text is untrusted: nothing outside these is ever interpreted.
library;

import 'package:markdown/markdown.dart' as md;

// ---- inline ---------------------------------------------------------------

/// `<kbd>x</kbd>` and its siblings become an element of the Markdown tag it stands for. An unclosed tag, or one
/// with attributes, stays the text it was.
class _TagSyntax extends md.InlineSyntax {
  _TagSyntax()
    : super(
        r'<(kbd|sub|sup|mark|b|strong|i|em|u|s|del|ins|small)>',
        startCharacter: 0x3c,
      );

  static const _same = {'b': 'strong', 'i': 'em', 's': 'del'};

  @override
  bool tryMatch(md.InlineParser parser, [int? startMatchPos]) {
    final open = pattern.matchAsPrefix(parser.source, parser.pos);
    if (open == null) return false;
    final name = open[1]!;
    // The cheap look first: many tags nobody closes must not each walk the rest.
    if (!parser.source.contains('</$name>', open.end)) return false;
    final end = _close(parser.source, open.end, '</$name>');
    if (end < 0) return false;
    parser.writeText();
    parser.addNode(
      md.Element(
        _same[name] ?? name,
        parser.document.parseInline(parser.source.substring(open.end, end)),
      ),
    );
    parser.consume(end + name.length + 3 - parser.pos);
    return true;
  }

  /// Where [close] starts at or after [from], skipping code spans; -1 when it does not.
  static int _close(String s, int from, String close) {
    var i = from;
    while (i < s.length) {
      if (s[i] == '`') {
        final run = _backticks.matchAsPrefix(s, i)![0]!;
        final end = s.indexOf(run, i + run.length);
        i = end < 0 ? i + run.length : end + run.length;
      } else if (s.startsWith(close, i)) {
        return i;
      } else {
        i++;
      }
    }
    return -1;
  }

  static final _backticks = RegExp('`+');

  @override
  bool onMatch(md.InlineParser parser, Match match) => true;
}

class _BreakSyntax extends md.InlineSyntax {
  _BreakSyntax() : super(r'<br\s*/?>', startCharacter: 0x3c);

  @override
  bool onMatch(md.InlineParser parser, Match match) {
    parser.addNode(md.Element.empty('br'));
    return true;
  }
}

/// A formula in a line, shown as code without its delimiters.
class _MathSyntax extends md.InlineSyntax {
  _MathSyntax(super.pattern);

  @override
  bool onMatch(md.InlineParser parser, Match match) {
    parser.addNode(md.Element.text('code', match[1]!.trim()));
    return true;
  }
}

final List<md.InlineSyntax> agentInlineSyntaxes = [
  _TagSyntax(),
  _BreakSyntax(),
  _MathSyntax(r'\$\$([^$]+?)\$\$'),
  _MathSyntax(r'\\\(([\s\S]+?)\\\)'),
  _MathSyntax(r'\\\[([\s\S]+?)\\\]'),
  // One `$` is also money and shell variables: the formula touches both delimiters, neither of which touches a
  // word (`R$10`), and the closing one is not before a number.
  _MathSyntax(
    r'(?<![\w$\\])\$(?![\s$])((?:\\.|[^$\\\n])+?)(?<![\s\\])\$(?![\w$])',
  ),
];

// ---- blocks ---------------------------------------------------------------

/// `$$` or `\[` on its own lines. Without the closing delimiter it is not math yet.
class _MathBlockSyntax extends md.BlockSyntax {
  const _MathBlockSyntax();

  @override
  RegExp get pattern => _open;
  static final _open = RegExp(r'^ {0,3}(\$\$|\\\[)(.*)$');

  static String _closer(String open) => open == r'$$' ? r'$$' : r'\]';

  @override
  bool canParse(md.BlockParser parser) {
    final m = _open.firstMatch(parser.current.content);
    if (m == null) return false;
    final close = _closer(m[1]!);
    var line = m[2]!;
    for (var i = 1; ; i++) {
      final at = line.indexOf(close);
      // Text after the closing delimiter: a formula inside a paragraph, the inline syntax's.
      if (at >= 0) return line.substring(at + close.length).trim().isEmpty;
      final next = parser.peek(i);
      if (next == null) return false;
      line = next.content;
    }
  }

  @override
  md.Node parse(md.BlockParser parser) {
    final m = _open.firstMatch(parser.current.content)!;
    final close = _closer(m[1]!);
    final tex = <String>[];
    var line = m[2]!;
    while (true) {
      parser.advance();
      final at = line.indexOf(close);
      if (at >= 0) {
        tex.add(line.substring(0, at));
        break;
      }
      tex.add(line);
      line = parser.current.content;
    }
    return md.Element('pre', [
      md.Element.text('code', tex.join('\n').trim())
        ..attributes['class'] = 'language-math',
    ]);
  }
}

final _fence = RegExp(r'^ {0,3}(```+|~~~+)');
final _codeSpan = RegExp(r'(`+)[\s\S]*?\1');

/// The lines from just after an opening `<name>` (whose line goes on with [first]) to its closing tag. A fence keeps
/// its tags as code; the same tag opened again inside closes first. Unclosed (streaming): all the rest.
({List<md.Line> inside, String after, bool closed}) _collect(
  md.BlockParser parser,
  String name,
  String first,
) {
  final inside = <md.Line>[];
  final close = '</$name>';
  final tags = RegExp('^ {0,3}<$name>|$close');
  var depth = 0;
  String? fence;
  var line = first;
  while (true) {
    parser.advance();
    final mark = _fence.firstMatch(line)?[1];
    if (fence != null) {
      if (mark != null && mark.startsWith(fence)) fence = null;
    } else if (mark != null) {
      fence = mark;
    } else {
      // A tag quoted in a code span is text: blank the spans, keeping every offset.
      final bare = line.replaceAllMapped(_codeSpan, (m) => ' ' * m[0]!.length);
      for (final m in tags.allMatches(bare)) {
        if (m[0] != close) {
          depth++;
        } else if (depth > 0) {
          depth--;
        } else {
          final before = line.substring(0, m.start);
          if (before.trim().isNotEmpty) inside.add(md.Line(before));
          return (inside: inside, after: line.substring(m.end), closed: true);
        }
      }
    }
    inside.add(md.Line(line));
    if (parser.isDone) break;
    line = parser.current.content;
  }
  // The closing tag still being written.
  final last = inside.last.content.trim();
  if (last.startsWith('<') && close.startsWith(last)) inside.removeLast();
  return (inside: inside, after: '', closed: false);
}

List<md.Node> _parse(md.BlockParser parser, List<md.Line> lines) =>
    md.BlockParser(lines, parser.document).parseLines();

/// [block], followed by the text written after its closing tag.
md.Node _followed(md.Element block, String after) => after.trim().isEmpty
    ? block
    : md.Element('group', [
        block,
        md.Element('p', [md.UnparsedContent(after.trim())]),
      ]);

class _DetailsSyntax extends md.BlockSyntax {
  const _DetailsSyntax();

  @override
  RegExp get pattern => _open;
  static final _open = RegExp(r'^ {0,3}<details>(.*)$');
  static final _summary = RegExp(r'^\s*<summary>([\s\S]*?)(</summary>|$)');

  @override
  md.Node parse(md.BlockParser parser) {
    final first = _open.firstMatch(parser.current.content)![1]!;
    final found = _collect(parser, 'details', first);
    var lines = found.inside;
    var title = '';
    final text = lines.map((l) => l.content).join('\n');
    final summary = _summary.firstMatch(text);
    if (summary != null) {
      title = summary[1]!.trim().replaceAll('\n', ' ');
      lines = text.substring(summary.end).split('\n').map(md.Line.new).toList();
    }
    return _followed(
      md.Element('details', [
        md.Element('summary', [md.UnparsedContent(title)]),
        ..._parse(parser, lines),
      ]),
      found.after,
    );
  }
}

/// The names that are HTML's own: their blocks are not an agent's tags.
const _html = {
  'a', 'abbr', 'acronym', 'address', 'applet', 'area', 'article', 'aside', //
  'audio', 'b', 'base', 'basefont', 'bdi', 'bdo', 'big', 'blockquote', 'body',
  'br', 'button', 'canvas', 'caption', 'center', 'cite', 'code', 'col',
  'colgroup', 'data', 'datalist', 'dd', 'del', 'details', 'dfn', 'dialog',
  'dir', 'div', 'dl', 'dt', 'em', 'embed', 'fieldset', 'figcaption', 'figure',
  'font', 'footer', 'form', 'frame', 'frameset', 'h1', 'h2', 'h3', 'h4', 'h5',
  'h6', 'head', 'header', 'hgroup', 'hr', 'html', 'i', 'iframe', 'img',
  'input', 'ins', 'kbd', 'label', 'legend', 'li', 'link', 'main', 'map',
  'mark', 'math', 'menu', 'menuitem', 'meta', 'meter', 'nav', 'noframes',
  'noscript', 'object', 'ol', 'optgroup', 'option', 'output', 'p', 'param',
  'picture', 'pre', 'progress', 'q', 'rp', 'rt', 'ruby', 's', 'samp', 'script',
  'search', 'section', 'select', 'slot', 'small', 'source', 'span', 'strike',
  'strong', 'style', 'sub', 'summary', 'sup', 'svg', 'table', 'tbody', 'td',
  'template', 'textarea', 'tfoot', 'th', 'thead', 'time', 'title', 'tr',
  'track', 'tt', 'u', 'ul', 'var', 'video', 'wbr',
};

/// `<name>` alone on a line (or the whole block on one): a card of rows when every line is `key: value`, of Markdown
/// otherwise.
class _TaggedSyntax extends md.BlockSyntax {
  const _TaggedSyntax();

  @override
  RegExp get pattern => _open;
  static final _open = RegExp(
    r'^ {0,3}<([a-z][a-z0-9_-]*)>(?:[ \t]*$|(?=.*</\1>[ \t]*$))',
  );
  static final _row = RegExp(r'^ {0,3}(\w[\w -]{0,39}):(?:[ \t]+(.*))?$');
  static final _startingRow = RegExp(r'^\s*[\w-]*:?\s*$');
  // `;` splits a value, except inside a code span.
  static final _item = RegExp(r'(?:`[^`]*`|[^;`]|`)+');

  @override
  bool canParse(md.BlockParser parser) {
    final m = _open.firstMatch(parser.current.content);
    return m != null && !_html.contains(m[1]);
  }

  @override
  md.Node parse(md.BlockParser parser) {
    final open = _open.firstMatch(parser.current.content)!;
    final name = open[1]!;
    final found = _collect(
      parser,
      name,
      parser.current.content.substring(open.end),
    );
    var lines = [
      for (final l in found.inside)
        if (!l.isBlankLine) l.content,
    ];
    // A key still being written does not turn the rows back into prose.
    if (!found.closed &&
        lines.length > 1 &&
        _startingRow.hasMatch(lines.last)) {
      lines = lines.sublist(0, lines.length - 1);
    }
    final rows = [for (final l in lines) _row.firstMatch(l)];
    final card = md.Element(
      'tagged',
      rows.isNotEmpty && !rows.contains(null)
          ? [
              for (final r in rows.nonNulls)
                md.Element('row', [
                  for (final v in _item.allMatches(r[2] ?? ''))
                    if (v[0]!.trim().isNotEmpty)
                      md.Element('value', [md.UnparsedContent(v[0]!.trim())]),
                ])..attributes['key'] = r[1]!,
            ]
          : _parse(parser, found.inside),
    )..attributes['name'] = name;
    return _followed(card, found.after);
  }
}

const List<md.BlockSyntax> agentBlockSyntaxes = [
  _DetailsSyntax(),
  _TaggedSyntax(),
  _MathBlockSyntax(),
];
