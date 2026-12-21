import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/git/sheets/sheet_frame.dart';

/// Asks for a pull request title and description: pops `(title, body)`, trimmed.
class PrSheet extends StatefulWidget {
  const PrSheet({super.key, required this.branch});
  final String branch;

  @override
  State<PrSheet> createState() => _PrSheetState();
}

class _PrSheetState extends State<PrSheet> {
  final _title = TextEditingController();
  final _body = TextEditingController();

  @override
  void dispose() {
    _title.dispose();
    _body.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SheetFrame(
    title: context.l10n.mobile_git_pr_sheet_pull_request_from(widget.branch),
    children: [
      TextField(
        key: const ValueKey('pr-title'),
        controller: _title,
        onChanged: (_) => setState(() {}),
        decoration: InputDecoration(
          labelText: context.l10n.mobile_crew_filters_field_title,
          border: OutlineInputBorder(),
        ),
      ),
      const SizedBox(height: Space.sm),
      TextField(
        key: const ValueKey('pr-body'),
        controller: _body,
        minLines: 3,
        maxLines: 8,
        decoration: InputDecoration(
          labelText: context.l10n.mobile_git_pr_sheet_description,
          border: OutlineInputBorder(),
        ),
      ),
      const SizedBox(height: Space.md),
      FilledButton(
        key: const ValueKey('pr-confirm'),
        onPressed: _title.text.trim().isEmpty
            ? null
            : () => Navigator.pop(context, (
                _title.text.trim(),
                _body.text.trim(),
              )),
        child: Text(context.l10n.mobile_git_pr_sheet_open_pull_request),
      ),
    ],
  );
}
