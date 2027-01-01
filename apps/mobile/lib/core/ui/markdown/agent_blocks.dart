import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';
import 'package:markdown/markdown.dart' as md;

import '../atlas_theme.dart';
import 'markdown_renderer.dart';

import 'package:atlas_mobile/core/ui/l10n.dart';

/// `<details>`: closed until pressed, its inside drawn as Markdown.
class MarkdownDetails extends StatefulWidget {
  const MarkdownDetails({
    super.key,
    required this.details,
    required this.renderer,
    required this.style,
  });

  final md.Element details;
  final MarkdownRenderer renderer;
  final TextStyle style;

  @override
  State<MarkdownDetails> createState() => _MarkdownDetailsState();
}

class _MarkdownDetailsState extends State<MarkdownDetails> {
  bool _open = false;
  final _taps = <TapGestureRecognizer>[];

  void _disposeTaps() {
    for (final t in _taps) {
      t.dispose();
    }
    _taps.clear();
  }

  @override
  void dispose() {
    _disposeTaps();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    _disposeTaps();
    final r = widget.renderer.withTaps(_taps);
    final c = r.colors;
    final nodes = widget.details.children!;
    final summary = (nodes.first as md.Element).children ?? const <md.Node>[];
    final title = widget.style.copyWith(fontWeight: FontWeight.w600);
    return Container(
      width: double.infinity,
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(Space.radiusSm),
        border: Border.all(color: c.borderSubtle),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Semantics(
            button: true,
            expanded: _open,
            child: InkWell(
              borderRadius: BorderRadius.circular(Space.radiusSm),
              onTap: () => setState(() => _open = !_open),
              child: Container(
                constraints: const BoxConstraints(minHeight: 44),
                padding: const EdgeInsets.symmetric(
                  horizontal: Space.md,
                  vertical: Space.sm,
                ),
                child: Row(
                  children: [
                    Icon(
                      _open ? Icons.expand_more : Icons.chevron_right,
                      size: MediaQuery.textScalerOf(context)
                          .scale(TextSize.headline),
                      color: c.muted,
                    ),
                    const SizedBox(width: Space.sm),
                    Expanded(
                      child: r.richText(
                        summary.every((n) => n.textContent.isEmpty)
                            ? TextSpan(text: context.l10n.common_details)
                            : r.inline(summary, title),
                        title,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
          if (_open)
            Padding(
              padding: const EdgeInsets.fromLTRB(
                Space.md,
                0,
                Space.md,
                Space.md,
              ),
              child: r.blocks(nodes.sublist(1), style: widget.style),
            ),
        ],
      ),
    );
  }
}

/// `> [!NOTE]` and its four siblings: an icon, the localized title and a color.
Widget markdownCallout(
  MarkdownRenderer r,
  md.Element alert,
  String kind,
  TextStyle style,
) {
  final c = r.colors;
  final l = r.context.l10n;
  final (icon, title, color) = switch (kind) {
    'tip' => (
      Icons.lightbulb_outline,
      l.mobile_markdown_callout_tip,
      c.success,
    ),
    'important' => (
      Icons.feedback_outlined,
      l.mobile_markdown_callout_important,
      c.series[1],
    ),
    'warning' => (
      Icons.warning_amber_rounded,
      l.mobile_markdown_callout_warning,
      c.warning,
    ),
    'caution' => (
      Icons.report_outlined,
      l.mobile_markdown_callout_caution,
      c.error,
    ),
    _ => (Icons.info_outline, l.mobile_markdown_callout_note, c.info),
  };
  return Container(
    width: double.infinity,
    padding: const EdgeInsets.all(Space.md),
    decoration: BoxDecoration(
      color: color.withValues(alpha: .08),
      border: Border(left: BorderSide(color: color, width: 3)),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            Icon(
              icon,
              size: MediaQuery.textScalerOf(r.context).scale(TextSize.title),
              color: color,
            ),
            const SizedBox(width: Space.sm),
            Flexible(
              child: Text(
                title,
                style: style.copyWith(
                  color: color,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
          ],
        ),
        const SizedBox(height: Space.xs),
        // The first child is the parser's English title.
        r.blocks(alert.children!.sublist(1), style: style),
      ],
    ),
  );
}

final _pill = RegExp(r'^[A-Z][A-Z0-9_]+$');

/// `completion-audit` is "Completion audit".
String _inWords(String name) {
  final words = name.replaceAll(RegExp('[-_]+'), ' ').trim();
  return words.isEmpty
      ? name
      : '${words[0].toUpperCase()}${words.substring(1)}';
}

/// A tagged block (`<completion-audit>`): a quiet card titled with the tag's name in words.
Widget markdownTagged(MarkdownRenderer r, md.Element tagged, TextStyle style) {
  final c = r.colors;
  final nodes = tagged.children!;
  final rows =
      nodes.firstOrNull is md.Element &&
      (nodes.first as md.Element).tag == 'row';
  final label = style.copyWith(color: c.muted, fontSize: TextSize.small);

  Widget value(md.Element v) {
    final text = v.textContent;
    if (text.toLowerCase() == 'none') {
      return Text(text, style: style.copyWith(color: c.muted));
    }
    if (_pill.hasMatch(text)) {
      return DecoratedBox(
        decoration: BoxDecoration(
          color: c.raised,
          borderRadius: BorderRadius.circular(Space.radius),
          border: Border.all(color: c.border),
        ),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: Space.sm),
          child: Text(
            text.replaceAll('_', ' '),
            style: label.copyWith(fontWeight: FontWeight.w600),
          ),
        ),
      );
    }
    return r.richText(r.inline(v.children ?? const [], style), style);
  }

  Widget row(md.Element row) {
    final values = (row.children ?? const <md.Node>[]).cast<md.Element>();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(_inWords(row.attributes['key']!), style: label),
        if (values.isEmpty)
          // i18n-ignore: a dash for an empty value
          Text('–', style: style.copyWith(color: c.muted)),
        for (final v in values)
          Padding(
            padding: const EdgeInsets.only(top: 2),
            child: values.length == 1
                ? value(v)
                : Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      SizedBox(
                        width: MediaQuery.textScalerOf(r.context)
                            .scale(Space.lg),
                        child: Text('•', style: style.copyWith(color: c.faint)),
                      ),
                      Expanded(child: value(v)),
                    ],
                  ),
          ),
      ],
    );
  }

  return Container(
    width: double.infinity,
    padding: const EdgeInsets.all(Space.md),
    decoration: BoxDecoration(
      color: c.base,
      borderRadius: BorderRadius.circular(Space.radiusSm),
      border: Border.all(color: c.borderSubtle),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          _inWords(tagged.attributes['name']!),
          style: style.copyWith(fontWeight: FontWeight.w600),
        ),
        const SizedBox(height: Space.sm),
        if (rows)
          for (final (i, n) in nodes.indexed) ...[
            if (i > 0) const SizedBox(height: Space.sm),
            row(n as md.Element),
          ]
        else
          r.blocks(nodes, style: style),
      ],
    ),
  );
}
