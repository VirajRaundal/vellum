import 'package:flutter/material.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/reader/selection/selection_resolver.dart';

class SelectionFloatingToolbar extends StatelessWidget {
  final VellumThemePalette palette;
  final HighlightColorToken activeColor;
  final bool isExistingHighlight;
  final String? singleWord;
  final ValueChanged<HighlightColorToken> onSelectColor;
  final VoidCallback? onDeleteHighlight;
  final VoidCallback onNote;
  final ValueChanged<String>? onDefineWord;
  final VoidCallback onCopy;
  final VoidCallback onSourcePeek;

  const SelectionFloatingToolbar({
    super.key,
    required this.palette,
    required this.activeColor,
    required this.isExistingHighlight,
    this.singleWord,
    required this.onSelectColor,
    this.onDeleteHighlight,
    required this.onNote,
    this.onDefineWord,
    required this.onCopy,
    required this.onSourcePeek,
  });

  @override
  Widget build(BuildContext context) {
    return Material(
      color: Colors.transparent,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
        decoration: BoxDecoration(
          color: palette.hudSurface,
          borderRadius: BorderRadius.circular(16),
          border: Border.all(
            color: palette.mutedForeground.withValues(alpha: 0.22),
          ),
          boxShadow: [
            BoxShadow(
              color: Colors.black.withValues(alpha: 0.22),
              blurRadius: 16,
              offset: const Offset(0, 6),
            ),
          ],
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            // Row 1: 5 highlight swatches + optional Delete button
            Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                for (final token in HighlightColorToken.values) ...[
                  GestureDetector(
                    key: ValueKey('hl_swatch_${token.token}'),
                    onTap: () => onSelectColor(token),
                    behavior: HitTestBehavior.opaque,
                    child: Container(
                      width: 28,
                      height: 28,
                      margin: const EdgeInsets.symmetric(horizontal: 4),
                      decoration: BoxDecoration(
                        shape: BoxShape.circle,
                        color: token.swatch(palette.isDark),
                        border: Border.all(
                          color: activeColor == token
                              ? palette.foreground
                              : Colors.transparent,
                          width: 2.2,
                        ),
                      ),
                    ),
                  ),
                ],
                if (isExistingHighlight && onDeleteHighlight != null) ...[
                  const SizedBox(width: 4),
                  IconButton(
                    key: const ValueKey('hl_delete_btn'),
                    icon: Icon(
                      Icons.delete_outline_rounded,
                      size: 20,
                      color: Colors.redAccent.shade200,
                    ),
                    tooltip: 'Delete Highlight',
                    visualDensity: VisualDensity.compact,
                    onPressed: onDeleteHighlight,
                  ),
                ],
              ],
            ),
            const SizedBox(height: 6),
            Divider(
              height: 1,
              thickness: 0.7,
              color: palette.mutedForeground.withValues(alpha: 0.2),
            ),
            const SizedBox(height: 6),
            // Row 2: Action buttons
            Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                _ToolbarAction(
                  key: const ValueKey('toolbar_note'),
                  icon: Icons.edit_note_rounded,
                  label: 'Note',
                  palette: palette,
                  onTap: onNote,
                ),
                if (singleWord != null && onDefineWord != null)
                  _ToolbarAction(
                    key: const ValueKey('toolbar_define'),
                    icon: Icons.menu_book_rounded,
                    label: 'Define',
                    palette: palette,
                    onTap: () => onDefineWord!(singleWord!),
                  ),
                _ToolbarAction(
                  key: const ValueKey('toolbar_copy'),
                  icon: Icons.copy_rounded,
                  label: 'Copy',
                  palette: palette,
                  onTap: onCopy,
                ),
                _ToolbarAction(
                  key: const ValueKey('toolbar_xray'),
                  icon: Icons.layers_outlined,
                  label: 'Source Peek',
                  palette: palette,
                  onTap: onSourcePeek,
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _ToolbarAction extends StatelessWidget {
  final IconData icon;
  final String label;
  final VellumThemePalette palette;
  final VoidCallback onTap;

  const _ToolbarAction({
    super.key,
    required this.icon,
    required this.label,
    required this.palette,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return InkWell(
      borderRadius: BorderRadius.circular(10),
      onTap: onTap,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 4),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(icon, size: 18, color: palette.foreground),
            const SizedBox(height: 2),
            Text(
              label,
              style: TextStyle(
                color: palette.foreground,
                fontSize: 10.5,
                fontWeight: FontWeight.w600,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class HighlightNoteResult {
  final String? noteMarkdown;
  final HighlightColorToken color;

  const HighlightNoteResult({
    required this.noteMarkdown,
    required this.color,
  });
}

Future<HighlightNoteResult?> showHighlightNoteSheet({
  required BuildContext context,
  required VellumThemePalette palette,
  required String quotedText,
  required HighlightColorToken initialColor,
  String? initialNoteMarkdown,
}) {
  return showModalBottomSheet<HighlightNoteResult>(
    context: context,
    isScrollControlled: true,
    backgroundColor: palette.hudSurface,
    shape: const RoundedRectangleBorder(
      borderRadius: BorderRadius.vertical(top: Radius.circular(22)),
    ),
    builder: (ctx) => _HighlightNoteSheet(
      palette: palette,
      quotedText: quotedText,
      initialColor: initialColor,
      initialNoteMarkdown: initialNoteMarkdown,
    ),
  );
}

class _HighlightNoteSheet extends StatefulWidget {
  final VellumThemePalette palette;
  final String quotedText;
  final HighlightColorToken initialColor;
  final String? initialNoteMarkdown;

  const _HighlightNoteSheet({
    required this.palette,
    required this.quotedText,
    required this.initialColor,
    this.initialNoteMarkdown,
  });

  @override
  State<_HighlightNoteSheet> createState() => _HighlightNoteSheetState();
}

class _HighlightNoteSheetState extends State<_HighlightNoteSheet> {
  late final TextEditingController _controller;
  late HighlightColorToken _color;

  @override
  void initState() {
    super.initState();
    _controller =
        TextEditingController(text: widget.initialNoteMarkdown ?? '');
    _color = widget.initialColor;
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final palette = widget.palette;
    final bottomInset = MediaQuery.viewInsetsOf(context).bottom;

    return Padding(
      padding: EdgeInsets.fromLTRB(20, 16, 20, bottomInset + 20),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Text(
                'Highlight Note (Markdown)',
                style: TextStyle(
                  color: palette.foreground,
                  fontSize: 16,
                  fontWeight: FontWeight.w700,
                ),
              ),
              const Spacer(),
              for (final token in HighlightColorToken.values)
                GestureDetector(
                  onTap: () => setState(() => _color = token),
                  child: Container(
                    width: 22,
                    height: 22,
                    margin: const EdgeInsets.only(left: 6),
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      color: token.swatch(palette.isDark),
                      border: Border.all(
                        color: _color == token
                            ? palette.foreground
                            : Colors.transparent,
                        width: 2,
                      ),
                    ),
                  ),
                ),
            ],
          ),
          const SizedBox(height: 10),
          Container(
            padding: const EdgeInsets.all(10),
            decoration: BoxDecoration(
              color: _color.wash(palette.isDark),
              borderRadius: BorderRadius.circular(10),
              border: Border(
                left: BorderSide(
                  color: _color.swatch(palette.isDark),
                  width: 3,
                ),
              ),
            ),
            child: Text(
              widget.quotedText,
              maxLines: 3,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                color: palette.foreground,
                fontSize: 13,
                fontStyle: FontStyle.italic,
              ),
            ),
          ),
          const SizedBox(height: 12),
          TextField(
            controller: _controller,
            maxLines: 5,
            minLines: 3,
            autofocus: true,
            style: TextStyle(color: palette.foreground, fontSize: 14),
            decoration: InputDecoration(
              hintText: 'Write notes, thoughts, or **Markdown**…',
              hintStyle: TextStyle(color: palette.mutedForeground),
              filled: true,
              fillColor: palette.background.withValues(alpha: 0.5),
              border: OutlineInputBorder(
                borderRadius: BorderRadius.circular(12),
                borderSide: BorderSide.none,
              ),
            ),
          ),
          const SizedBox(height: 12),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: [
              TextButton(
                onPressed: () => Navigator.of(context).pop(),
                child: Text(
                  'Cancel',
                  style: TextStyle(color: palette.mutedForeground),
                ),
              ),
              const SizedBox(width: 8),
              FilledButton(
                style: FilledButton.styleFrom(
                  backgroundColor: palette.accent,
                  foregroundColor: Colors.white,
                ),
                onPressed: () {
                  final trimmed = _controller.text.trim();
                  Navigator.of(context).pop(
                    HighlightNoteResult(
                      noteMarkdown: trimmed.isEmpty ? null : trimmed,
                      color: _color,
                    ),
                  );
                },
                child: const Text('Save Note'),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
