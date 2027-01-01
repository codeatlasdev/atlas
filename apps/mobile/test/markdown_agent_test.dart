// What an agent writes never shows as raw marks: the tags, folds, callouts, tagged blocks and math it uses are drawn,
// and everything else stays the text it was.
import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/core/protocol/timeline_items.dart';
import 'package:atlas_mobile/core/protocol/turn_recap.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/markdown/atlas_markdown.dart';
import 'package:atlas_mobile/core/ui/markdown/code_block.dart';
import 'package:atlas_mobile/features/crew/run/run_view.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

Future<void> pump(WidgetTester tester, String md) => tester.pumpWidget(
  MaterialApp(
    theme: atlasTheme(),
    home: Scaffold(
      body: SingleChildScrollView(
        child: SizedBox(width: 360, child: AtlasMarkdown(md)),
      ),
    ),
  ),
);

/// Every run of text on screen.
String plain(WidgetTester tester) => [
  for (final w in tester.widgetList<RichText>(find.byType(RichText)))
    w.text.toPlainText(),
].join('\n');

/// The style a piece of text is drawn with, inherited styles merged.
TextStyle styleOf(WidgetTester tester, String text) {
  TextStyle? found;
  for (final w in tester.widgetList<RichText>(find.byType(RichText))) {
    void walk(InlineSpan span, TextStyle style) {
      if (span is! TextSpan) return;
      final s = style.merge(span.style);
      if (span.text?.contains(text) ?? false) found ??= s;
      for (final c in span.children ?? const <InlineSpan>[]) {
        walk(c, s);
      }
    }

    walk(w.text, const TextStyle());
  }
  return found!;
}

const audit = '''
<completion-audit>
skipped: undo a turn with its files; channels on the `phone; tablet`
failed: none
unverified_work: real engines
status: INCOMPLETE
</completion-audit>''';

void main() {
  testWidgets('the inline tags are drawn, not shown', (tester) async {
    await pump(
      tester,
      'Press <kbd>Cmd</kbd>, H<sub>2</sub>O, x<sup>n</sup> <mark>marked</mark> '
      '<b>bee</b> <strong>strong</strong> <i>eye</i> <em>emm</em> <u>under</u> '
      '<s>gone</s> <del>dell</del> <ins>inn</ins> <small>tiny</small> a<br>b<br/>c',
    );
    expect(plain(tester), isNot(contains('<')));
    expect(find.text('Cmd'), findsOneWidget);
    // Scripts stay in the line they belong to.
    expect(plain(tester), contains('H₂O, xⁿ'));
    expect(plain(tester), contains('a\nb\nc'));
    expect(styleOf(tester, 'bee').fontWeight, FontWeight.w700);
    expect(styleOf(tester, 'eye').fontStyle, FontStyle.italic);
    expect(styleOf(tester, 'under').decoration, TextDecoration.underline);
    expect(styleOf(tester, 'inn').decoration, TextDecoration.underline);
    expect(styleOf(tester, 'gone').decoration, TextDecoration.lineThrough);
    expect(styleOf(tester, 'marked').backgroundColor, isNotNull);
    expect(styleOf(tester, 'tiny').fontSize, lessThan(TextSize.bodyLg));
  });

  testWidgets('a <br> in a table cell breaks the line', (tester) async {
    await pump(tester, '| a |\n|---|\n| one<br>two |\n');
    expect(plain(tester), contains('one\ntwo'));
  });

  testWidgets('other tags, attributes and unclosed tags stay text', (
    tester,
  ) async {
    const hostile =
        'x <img src=y onerror=alert(1)> <script>alert(1)</script> '
        '<b onclick="a()">n</b> <span>s</span> <kbd>open';
    await pump(tester, '$hostile\n\n<script>\nsteal()\n</script>\n');
    for (final t in [
      '<img src=y onerror=alert(1)>',
      '<script>alert(1)</script>',
      '<b onclick="a()">n</b>',
      '<span>s</span>',
      '<kbd>open',
      'steal()',
    ]) {
      expect(plain(tester), contains(t));
    }
    expect(find.byType(Image), findsNothing);
  });

  testWidgets('nothing changes inside code spans and fences', (tester) async {
    await pump(
      tester,
      '`<b>x</b> \$y\$`\n\n```\n<kbd>K</kbd>\n<completion-audit>\n\$\$z\$\$\n```\n\n'
      '<b>bold `</b>` still</b>',
    );
    expect(find.text('<b>x</b> \$y\$'), findsOneWidget);
    expect(
      plain(tester),
      contains('<kbd>K</kbd>\n<completion-audit>\n\$\$z\$\$'),
    );
    expect(find.text('</b>'), findsOneWidget);
    expect(styleOf(tester, 'still').fontWeight, FontWeight.w700);
  });

  testWidgets('details is a closed fold with markdown inside', (tester) async {
    await pump(
      tester,
      '<details>\n<summary>The <b>log</b></summary>\n\nTwo **lines**\n\n- of it\n'
      '```\n</details>\n```\n</details>\nafter',
    );
    expect(plain(tester), contains('The log'));
    expect(plain(tester), contains('after'));
    expect(plain(tester), isNot(contains('Two')));
    expect(plain(tester), isNot(contains('<')));
    await tester.tap(find.textContaining('The log', findRichText: true));
    await tester.pumpAndSettle();
    expect(plain(tester), contains('Two lines'));
    expect(plain(tester), contains('of it'));
    expect(plain(tester), isNot(contains('**')));
    // The closing tag inside the fence is code, not the end of the fold.
    expect(plain(tester), contains('</details>'));
  });

  testWidgets('details on one line, and without a summary', (tester) async {
    await pump(tester, '<details> **hidden** </details>');
    expect(find.text('Details'), findsOneWidget);
    expect(plain(tester), isNot(contains('hidden')));
    await tester.tap(find.text('Details'));
    await tester.pumpAndSettle();
    expect(plain(tester), contains('hidden'));
    expect(plain(tester), isNot(contains('*')));
  });

  testWidgets('the five callouts have an icon and their title', (tester) async {
    for (final (mark, title) in [
      ('NOTE', 'Note'),
      ('TIP', 'Tip'),
      ('IMPORTANT', 'Important'),
      ('WARNING', 'Warning'),
      ('CAUTION', 'Caution'),
    ]) {
      await pump(tester, '> [!$mark]\n> Nothing was **published**.\n');
      expect(find.text(title), findsOneWidget);
      expect(find.byType(Icon), findsOneWidget);
      expect(plain(tester), contains('Nothing was published.'));
      expect(plain(tester), isNot(contains('[!')));
    }
  });

  testWidgets('a tagged block of key: value lines is rows', (tester) async {
    await pump(tester, 'Done.\n$audit\nafter');
    expect(find.text('Completion audit'), findsOneWidget);
    for (final t in [
      'Skipped',
      'undo a turn with its files',
      'Failed',
      'Unverified work',
      'real engines',
      'after',
    ]) {
      expect(plain(tester), contains(t));
    }
    // A `;` inside a code span splits nothing.
    expect(find.text('phone; tablet'), findsOneWidget);
    expect(plain(tester), isNot(contains('files;')));
    expect(plain(tester), isNot(contains('<')));
    expect(plain(tester), isNot(contains('Skipped:')));
    expect(styleOf(tester, 'none').color, AtlasColors.dark.muted);
    // One all-caps word is a pill of its own.
    expect(
      find.ancestor(
        of: find.text('INCOMPLETE'),
        matching: find.byType(DecoratedBox),
      ),
      findsWidgets,
    );
  });

  testWidgets('a tagged block of prose is markdown, also on one line', (
    tester,
  ) async {
    await pump(
      tester,
      '<final_note>\nIt **works**.\n</final_note>\n\n<verdict>ship it</verdict>',
    );
    expect(find.text('Final note'), findsOneWidget);
    expect(find.text('Verdict'), findsOneWidget);
    expect(plain(tester), contains('It works.'));
    expect(plain(tester), contains('ship it'));
    expect(plain(tester), isNot(contains('<')));
    expect(plain(tester), isNot(contains('*')));
  });

  testWidgets('every prefix of a streamed answer draws', (tester) async {
    const answer =
        'Ready <kbd>K</kbd> \$O(n)\$\n\n<details>\n<summary>Log</summary>\n- a\n'
        '</details>\n\n> [!TIP]\n> x\n\n\$\$\nT(n)\n\$\$\n\n$audit';
    for (var i = 0; i <= answer.length; i++) {
      await pump(tester, answer.substring(0, i));
      expect(tester.takeException(), isNull, reason: answer.substring(0, i));
    }
  });

  testWidgets('an unclosed tagged block holds the rest, no partial tag', (
    tester,
  ) async {
    await pump(tester, '<completion-audit>\nfailed: none\nstat');
    expect(find.text('Completion audit'), findsOneWidget);
    expect(plain(tester), isNot(contains('failed:')));
    expect(plain(tester), isNot(contains('stat')));
    await pump(tester, '<completion-audit>\nfailed: none\n</completion-au');
    expect(plain(tester), isNot(contains('</')));
    expect(plain(tester), contains('none'));
  });

  testWidgets('math is code without its delimiters, money is money', (
    tester,
  ) async {
    await pump(
      tester,
      'Cost \$O(n \\log n)\$, so \$\$T(n) = n\$\$ and \\(a+b\\) or \\[c\\].\n\n'
      '\$\$\n\\frac{n}{2}\n\$\$\n\n\\[\nE = mc^2\n\\]\n\n'
      'It is \$5 and \$10, R\$10 or R\$ 20, US\$3-\$4, \$HOME and \$PATH.',
    );
    for (final t in [r'O(n \log n)', 'T(n) = n', 'a+b', 'c']) {
      expect(find.text(t), findsOneWidget);
    }
    expect(find.byType(AtlasCodeBlock), findsNWidgets(2));
    expect(plain(tester), contains(r'\frac{n}{2}'));
    expect(plain(tester), contains('E = mc^2'));
    expect(
      plain(tester),
      contains(r'It is $5 and $10, R$10 or R$ 20, US$3-$4, $HOME and $PATH.'),
    );
    expect(plain(tester), isNot(contains(r'$$')));
  });

  test('a path that is a URL scheme is not a changed file', () {
    FileDelta file(String path) => FileDelta(path, 'write', 1, 1);
    final call = ToolRow(
      startedAt: 0,
      callId: 'c',
      tool: 'write',
      status: ToolStatus.ok,
      files: [
        file('agent://Main'),
        file('local://plan.md'),
        file('https://example.com/a'),
        file('file:///tmp/a.txt'),
        file('lib/a.dart'),
      ],
    );
    expect(filesOf([call]), (files: 2, added: 2, removed: 2));
    final recap = Recap.of([
      for (final p in ['local://x.md', 'agent://a', 'src/a.rs'])
        ToolItem(id: p, name: 'write', status: 'done', detail: p),
    ]);
    expect(recap.files, ['src/a.rs']);
  });
}
