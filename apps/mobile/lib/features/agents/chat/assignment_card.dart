import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/markdown/atlas_markdown.dart';

final _fence = RegExp(r'^\s*(```|~~~)');
final _marker = RegExp(r'^\s*(?:[-*+>]|\d+[.)])\s+');
final _link = RegExp(r'!?\[([^\]]*)\]\([^)]*\)');
final _emphasis = RegExp(r'\*\*|__|`|(?<![\w*])\*(?=\S)|(?<=\S)\*(?![\w*])');
final _sentence = RegExp(r'^.*?[.!?](?=\s|$)');

/// The first sentence of [markdown] that says something, without its marks: headings, code blocks,
/// tables and rules say nothing by themselves. Falls back to the first heading's words.
String assignmentSummary(String markdown) {
  var fenced = false;
  String? heading;
  for (final raw in markdown.split('\n')) {
    if (_fence.hasMatch(raw)) {
      fenced = !fenced;
      continue;
    }
    var line = raw.trim();
    if (fenced || line.isEmpty || line.startsWith('|')) continue;
    if (line.startsWith('#')) {
      heading ??= line.replaceFirst(RegExp(r'^#+\s*'), '');
      continue;
    }
    line = line
        .replaceFirst(_marker, '')
        .replaceAllMapped(_link, (m) => m[1]!)
        .replaceAll(_emphasis, '')
        .trim();
    if (!line.contains(RegExp(r'[\p{L}\p{N}]', unicode: true))) continue;
    return _sentence.firstMatch(line)?.group(0) ?? line;
  }
  return heading ?? markdown.trim();
}

/// What a subagent was asked to do, on top of its thread and folded: it is often a page long.
class AssignmentCard extends StatefulWidget {
  const AssignmentCard(this.text, {super.key});
  final String text;

  @override
  State<AssignmentCard> createState() => _AssignmentCardState();
}

class _AssignmentCardState extends State<AssignmentCard> {
  bool _open = false;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final theme = Theme.of(context).textTheme;
    return Padding(
      padding: const EdgeInsets.only(top: Space.md),
      child: Material(
        color: c.base,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(Space.radius),
          side: BorderSide(color: c.borderSubtle),
        ),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: () => setState(() => _open = !_open),
          child: Padding(
            padding: const EdgeInsets.all(Space.md),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Row(
                  children: [
                    Expanded(
                      child: Text(
                        context.l10n.mobile_agents_tab_assignment,
                        style: theme.titleSmall,
                      ),
                    ),
                    Icon(
                      _open ? Icons.expand_less : Icons.expand_more,
                      size: 18,
                      color: c.muted,
                    ),
                  ],
                ),
                const SizedBox(height: Space.xs),
                if (_open)
                  // Not selectable: a tap anywhere folds it again.
                  AtlasMarkdown(widget.text, selectable: false)
                else
                  Text(
                    assignmentSummary(widget.text),
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: theme.bodyMedium!.copyWith(color: c.muted),
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
