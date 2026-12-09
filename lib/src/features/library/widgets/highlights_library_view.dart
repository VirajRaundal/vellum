import 'package:flutter/material.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/reader/pagination/models.dart';
import 'package:vellum/src/features/reader/selection/selection_resolver.dart';
import 'package:vellum/src/features/reader/selection/selection_toolbar.dart';
import 'package:vellum/src/rust/storage/catalog.dart';

/// In-app notebook view displaying all highlights and Markdown notes across books.
class HighlightsLibraryView extends StatefulWidget {
  final List<LibraryAnnotationItem> annotations;
  final List<BookCatalogItem> books;
  final VellumThemePalette palette;
  final void Function(String bookId, ReadingAnchor anchor) onOpenAnnotation;
  final Future<void> Function({
    required LibraryAnnotationItem item,
    required String colorToken,
    String? noteMarkdown,
  }) onUpdateAnnotation;
  final Future<void> Function(String annotationId) onDeleteAnnotation;

  const HighlightsLibraryView({
    super.key,
    required this.annotations,
    required this.books,
    required this.palette,
    required this.onOpenAnnotation,
    required this.onUpdateAnnotation,
    required this.onDeleteAnnotation,
  });

  @override
  State<HighlightsLibraryView> createState() => _HighlightsLibraryViewState();
}

class _HighlightsLibraryViewState extends State<HighlightsLibraryView> {
  final TextEditingController _searchController = TextEditingController();
  String _query = '';
  bool _notesOnly = false;
  HighlightColorToken? _selectedColor;
  String? _selectedBookId;

  @override
  void dispose() {
    _searchController.dispose();
    super.dispose();
  }

  List<LibraryAnnotationItem> get _filtered {
    final q = _query.trim().toLowerCase();
    return widget.annotations.where((item) {
      if (_selectedBookId != null && item.bookId != _selectedBookId) {
        return false;
      }
      if (_notesOnly && (item.noteMarkdown?.trim().isEmpty ?? true)) {
        return false;
      }
      if (_selectedColor != null &&
          HighlightColorToken.fromToken(item.colorToken) != _selectedColor) {
        return false;
      }
      if (q.isEmpty) return true;
      return item.quotedText.toLowerCase().contains(q) ||
          (item.noteMarkdown?.toLowerCase().contains(q) ?? false) ||
          item.bookTitle.toLowerCase().contains(q) ||
          (item.bookAuthor?.toLowerCase().contains(q) ?? false);
    }).toList(growable: false);
  }

  Future<void> _editAnnotation(LibraryAnnotationItem item) async {
    final res = await showHighlightNoteSheet(
      context: context,
      palette: widget.palette,
      quotedText: item.quotedText,
      initialColor: HighlightColorToken.fromToken(item.colorToken),
      initialNoteMarkdown: item.noteMarkdown,
    );
    if (res == null) return;
    await widget.onUpdateAnnotation(
      item: item,
      colorToken: res.color.token,
      noteMarkdown: res.noteMarkdown,
    );
  }

  Future<void> _confirmDelete(LibraryAnnotationItem item) async {
    final palette = widget.palette;
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: palette.hudSurface,
        title: Text(
          'Delete Highlight?',
          style: TextStyle(color: palette.foreground),
        ),
        content: Text(
          'Remove this highlight and any attached note from "${item.bookTitle}"?',
          style: TextStyle(color: palette.mutedForeground),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: Colors.redAccent.shade200,
              foregroundColor: Colors.white,
            ),
            onPressed: () => Navigator.of(ctx).pop(true),
            child: const Text('Delete'),
          ),
        ],
      ),
    );
    if (confirmed == true) {
      await widget.onDeleteAnnotation(item.annotationId);
    }
  }

  @override
  Widget build(BuildContext context) {
    final palette = widget.palette;
    final items = _filtered;

    final annotatedBooks = <String, String>{};
    for (final a in widget.annotations) {
      annotatedBooks.putIfAbsent(a.bookId, () => a.bookTitle);
    }

    return CustomScrollView(
      slivers: [
        SliverAppBar(
          pinned: true,
          backgroundColor: palette.background,
          foregroundColor: palette.foreground,
          title: Text(
            'Notes & Highlights',
            style: TextStyle(
              fontWeight: FontWeight.w800,
              letterSpacing: -0.4,
              color: palette.foreground,
            ),
          ),
          actions: [
            if (widget.annotations.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(right: 16),
                child: Center(
                  child: Container(
                    padding:
                        const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
                    decoration: BoxDecoration(
                      color: palette.accent.withValues(alpha: 0.14),
                      borderRadius: BorderRadius.circular(12),
                    ),
                    child: Text(
                      '${items.length}',
                      style: TextStyle(
                        color: palette.accent,
                        fontSize: 12,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                ),
              ),
          ],
        ),
        SliverToBoxAdapter(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 4, 16, 8),
            child: TextField(
              key: const ValueKey('notes_search_input'),
              controller: _searchController,
              style: TextStyle(color: palette.foreground, fontSize: 14),
              decoration: InputDecoration(
                hintText: 'Search highlights, notes, or book titles…',
                hintStyle: TextStyle(color: palette.mutedForeground),
                prefixIcon: Icon(Icons.search_rounded, color: palette.accent),
                suffixIcon: _query.isNotEmpty
                    ? IconButton(
                        icon: Icon(
                          Icons.clear_rounded,
                          color: palette.mutedForeground,
                        ),
                        onPressed: () {
                          _searchController.clear();
                          setState(() => _query = '');
                        },
                      )
                    : null,
                filled: true,
                fillColor: palette.hudSurface,
                contentPadding:
                    const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
                border: OutlineInputBorder(
                  borderRadius: BorderRadius.circular(14),
                  borderSide: BorderSide(
                    color: palette.mutedForeground.withValues(alpha: 0.18),
                  ),
                ),
                enabledBorder: OutlineInputBorder(
                  borderRadius: BorderRadius.circular(14),
                  borderSide: BorderSide(
                    color: palette.mutedForeground.withValues(alpha: 0.18),
                  ),
                ),
              ),
              onChanged: (v) => setState(() => _query = v),
            ),
          ),
        ),
        SliverToBoxAdapter(
          child: SizedBox(
            height: 44,
            child: ListView(
              scrollDirection: Axis.horizontal,
              padding: const EdgeInsets.symmetric(horizontal: 16),
              children: [
                Padding(
                  padding: const EdgeInsets.only(right: 8),
                  child: FilterChip(
                    key: const ValueKey('notes_filter_with_notes'),
                    showCheckmark: false,
                    selectedColor: palette.accent.withValues(alpha: 0.16),
                    side: BorderSide(
                      color: _notesOnly
                          ? palette.accent
                          : palette.mutedForeground.withValues(alpha: 0.25),
                    ),
                    avatar: Icon(
                      Icons.sticky_note_2_outlined,
                      size: 16,
                      color: _notesOnly ? palette.accent : palette.mutedForeground,
                    ),
                    label: Text(
                      'With Notes',
                      style: TextStyle(
                        color: _notesOnly ? palette.accent : palette.foreground,
                        fontWeight: _notesOnly ? FontWeight.w700 : FontWeight.w500,
                      ),
                    ),
                    selected: _notesOnly,
                    onSelected: (v) => setState(() => _notesOnly = v),
                  ),
                ),
                if (annotatedBooks.length > 1)
                  Padding(
                    padding: const EdgeInsets.only(right: 8),
                    child: PopupMenuButton<String?>(
                      initialValue: _selectedBookId,
                      onSelected: (id) => setState(() => _selectedBookId = id),
                      itemBuilder: (_) => [
                        const PopupMenuItem<String?>(
                          value: null,
                          child: Text('All Books'),
                        ),
                        for (final entry in annotatedBooks.entries)
                          PopupMenuItem<String?>(
                            value: entry.key,
                            child: Text(
                              entry.value,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                          ),
                      ],
                      child: Chip(
                        avatar: Icon(
                          Icons.menu_book_outlined,
                          size: 16,
                          color: _selectedBookId != null
                              ? palette.accent
                              : palette.mutedForeground,
                        ),
                        label: Text(
                          _selectedBookId == null
                              ? 'All Books'
                              : (annotatedBooks[_selectedBookId] ?? 'Book'),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                    ),
                  ),
                for (final token in HighlightColorToken.values)
                  Padding(
                    padding: const EdgeInsets.only(right: 8),
                    child: FilterChip(
                      key: ValueKey('notes_color_${token.token}'),
                      showCheckmark: false,
                      selectedColor:
                          token.swatch(palette.isDark).withValues(alpha: 0.18),
                      side: BorderSide(
                        color: _selectedColor == token
                            ? token.swatch(palette.isDark)
                            : palette.mutedForeground.withValues(alpha: 0.25),
                      ),
                      avatar: Container(
                        width: 12,
                        height: 12,
                        decoration: BoxDecoration(
                          shape: BoxShape.circle,
                          color: token.swatch(palette.isDark),
                        ),
                      ),
                      label: Text(
                        token.label,
                        style: TextStyle(
                          color: palette.foreground,
                          fontWeight: _selectedColor == token
                              ? FontWeight.w700
                              : FontWeight.w500,
                        ),
                      ),
                      selected: _selectedColor == token,
                      onSelected: (selected) => setState(
                        () => _selectedColor = selected ? token : null,
                      ),
                    ),
                  ),
              ],
            ),
          ),
        ),
        if (items.isEmpty)
          SliverFillRemaining(
            hasScrollBody: false,
            child: Center(
              child: Padding(
                padding: const EdgeInsets.all(32),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(
                      Icons.bookmarks_outlined,
                      size: 50,
                      color: palette.mutedForeground,
                    ),
                    const SizedBox(height: 12),
                    Text(
                      widget.annotations.isEmpty
                          ? 'No highlights or notes yet'
                          : 'No matching highlights',
                      style: TextStyle(
                        color: palette.foreground,
                        fontSize: 16.5,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    const SizedBox(height: 6),
                    Text(
                      widget.annotations.isEmpty
                          ? 'Long-press any passage while reading to highlight text or write a note.'
                          : 'Try clearing your search or filter chips.',
                      textAlign: TextAlign.center,
                      style: TextStyle(
                        color: palette.mutedForeground,
                        fontSize: 13.5,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          )
        else
          SliverPadding(
            padding: const EdgeInsets.fromLTRB(16, 8, 16, 96),
            sliver: SliverList.separated(
              itemCount: items.length,
              separatorBuilder: (_, __) => const SizedBox(height: 12),
              itemBuilder: (context, index) {
                final item = items[index];
                return _AnnotationCard(
                  item: item,
                  palette: palette,
                  onTap: () => widget.onOpenAnnotation(
                    item.bookId,
                    ReadingAnchor(
                      chapterIndex: item.chapterIndex,
                      blockId: item.startBlockId,
                      utf16Offset: item.startUtf16,
                    ),
                  ),
                  onEdit: () => _editAnnotation(item),
                  onDelete: () => _confirmDelete(item),
                );
              },
            ),
          ),
      ],
    );
  }
}

class _AnnotationCard extends StatelessWidget {
  final LibraryAnnotationItem item;
  final VellumThemePalette palette;
  final VoidCallback onTap;
  final VoidCallback onEdit;
  final VoidCallback onDelete;

  const _AnnotationCard({
    required this.item,
    required this.palette,
    required this.onTap,
    required this.onEdit,
    required this.onDelete,
  });

  @override
  Widget build(BuildContext context) {
    final colorToken = HighlightColorToken.fromToken(item.colorToken);
    final swatch = colorToken.swatch(palette.isDark);
    final wash = colorToken.wash(palette.isDark);
    final hasNote = item.noteMarkdown != null && item.noteMarkdown!.trim().isNotEmpty;

    return Material(
      color: palette.hudSurface,
      borderRadius: BorderRadius.circular(16),
      child: InkWell(
        borderRadius: BorderRadius.circular(16),
        onTap: onTap,
        child: Container(
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(16),
            border: Border.all(
              color: palette.mutedForeground.withValues(alpha: 0.16),
            ),
          ),
          child: IntrinsicHeight(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Container(
                  width: 5,
                  decoration: BoxDecoration(
                    color: swatch,
                    borderRadius: const BorderRadius.horizontal(
                      left: Radius.circular(16),
                    ),
                  ),
                ),
                Expanded(
                  child: Padding(
                    padding: const EdgeInsets.fromLTRB(12, 10, 8, 12),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            Expanded(
                              child: Text(
                                item.bookTitle,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  color: palette.accent,
                                  fontSize: 12.5,
                                  fontWeight: FontWeight.w700,
                                ),
                              ),
                            ),
                            const SizedBox(width: 6),
                            Container(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 7,
                                vertical: 2,
                              ),
                              decoration: BoxDecoration(
                                color: palette.background,
                                borderRadius: BorderRadius.circular(8),
                              ),
                              child: Text(
                                'Ch ${item.chapterIndex + 1}',
                                style: TextStyle(
                                  color: palette.mutedForeground,
                                  fontSize: 11,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                            ),
                            IconButton(
                              key: ValueKey('edit_note_${item.annotationId}'),
                              icon: Icon(
                                Icons.edit_outlined,
                                size: 18,
                                color: palette.mutedForeground,
                              ),
                              tooltip: 'Edit Note & Color',
                              visualDensity: VisualDensity.compact,
                              onPressed: onEdit,
                            ),
                            IconButton(
                              key: ValueKey('delete_note_${item.annotationId}'),
                              icon: Icon(
                                Icons.delete_outline_rounded,
                                size: 18,
                                color: palette.mutedForeground,
                              ),
                              tooltip: 'Delete Highlight',
                              visualDensity: VisualDensity.compact,
                              onPressed: onDelete,
                            ),
                          ],
                        ),
                        const SizedBox(height: 6),
                        Container(
                          width: double.infinity,
                          padding: const EdgeInsets.symmetric(
                            horizontal: 10,
                            vertical: 8,
                          ),
                          decoration: BoxDecoration(
                            color: wash.withValues(alpha: 0.22),
                            borderRadius: BorderRadius.circular(10),
                          ),
                          child: Text(
                            item.quotedText,
                            style: TextStyle(
                              color: palette.foreground,
                              fontSize: 13.5,
                              height: 1.45,
                            ),
                          ),
                        ),
                        if (hasNote) ...[
                          const SizedBox(height: 8),
                          Row(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Padding(
                                padding: const EdgeInsets.only(top: 2),
                                child: Icon(
                                  Icons.notes_rounded,
                                  size: 15,
                                  color: palette.accent,
                                ),
                              ),
                              const SizedBox(width: 6),
                              Expanded(
                                child: Text(
                                  item.noteMarkdown!.trim(),
                                  style: TextStyle(
                                    color: palette.foreground,
                                    fontSize: 13,
                                    fontWeight: FontWeight.w500,
                                    height: 1.4,
                                  ),
                                ),
                              ),
                            ],
                          ),
                        ],
                      ],
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
