import 'dart:io';
import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:path/path.dart' as p;
import 'package:share_plus/share_plus.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/library/state/library_controller.dart';
import 'package:vellum/src/features/library/widgets/global_search_sheet.dart';
import 'package:vellum/src/features/library/widgets/highlights_library_view.dart';
import 'package:vellum/src/features/reader/pagination/models.dart';
import 'package:vellum/src/features/reader/reader_screen.dart';
import 'package:vellum/src/rust/storage/catalog.dart';

class BookshelfLibraryScreen extends ConsumerStatefulWidget {
  const BookshelfLibraryScreen({super.key});

  @override
  ConsumerState<BookshelfLibraryScreen> createState() =>
      _BookshelfLibraryScreenState();
}

class _BookshelfLibraryScreenState
    extends ConsumerState<BookshelfLibraryScreen> {
  int _selectedTabIndex = 0;
  Future<void> _pickAndImportPdfs() async {
    final result = await FilePicker.platform.pickFiles(
      type: FileType.custom,
      allowedExtensions: const ['pdf'],
      allowMultiple: true,
    );
    if (result == null) return;
    final paths = result.paths.whereType<String>().toList();
    if (paths.isEmpty) return;
    await ref.read(libraryControllerProvider.notifier).importPdfPaths(paths);
  }

  Future<void> _openBook(
    BuildContext context,
    String bookId, {
    ReadingAnchor? anchor,
  }) async {
    await Navigator.of(context).push<void>(
      MaterialPageRoute<void>(
        builder: (_) => VellumReaderScreen(
          bookId: bookId,
          initialAnchor: anchor,
        ),
      ),
    );
    if (mounted) {
      await ref.read(libraryControllerProvider.notifier).refreshBooks();
    }
  }

  Future<void> _showBookActionsSheet(
    BuildContext context,
    BookCatalogItem book,
    VellumThemePalette palette,
  ) {
    final controller = ref.read(libraryControllerProvider.notifier);

    return showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      backgroundColor: palette.hudSurface,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(22)),
      ),
      builder: (ctx) => SafeArea(
        child: ConstrainedBox(
          constraints: BoxConstraints(
            maxHeight: MediaQuery.sizeOf(ctx).height * 0.85,
          ),
          child: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
            const SizedBox(height: 10),
            Container(
              width: 38,
              height: 4,
              decoration: BoxDecoration(
                color: palette.mutedForeground.withValues(alpha: 0.35),
                borderRadius: BorderRadius.circular(2),
              ),
            ),
            ListTile(
              title: Text(
                book.title,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  color: palette.foreground,
                  fontWeight: FontWeight.w700,
                ),
              ),
              subtitle: Text(
                '${book.author ?? 'Unknown author'} · ${book.totalChapters} chapters · ${(book.progressRatio * 100).round()}% read',
                style: TextStyle(
                  color: palette.mutedForeground,
                  fontSize: 12,
                ),
              ),
            ),
            Divider(color: palette.mutedForeground.withValues(alpha: 0.16)),
            ListTile(
              key: const ValueKey('book_action_shelves'),
              leading: Icon(Icons.folder_copy_outlined, color: palette.accent),
              title: Text(
                'Shelves & Folders',
                style: TextStyle(color: palette.foreground),
              ),
              subtitle: Text(
                book.tags.isEmpty
                    ? 'Not in any shelf'
                    : book.tags.join(' · '),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  color: palette.mutedForeground,
                  fontSize: 11.5,
                ),
              ),
              onTap: () {
                Navigator.of(ctx).pop();
                _showBookShelvesSheet(context, book, palette);
              },
            ),
            ListTile(
              key: const ValueKey('book_action_edit_metadata'),
              leading: Icon(Icons.edit_outlined, color: palette.accent),
              title: Text(
                'Edit Title & Author',
                style: TextStyle(color: palette.foreground),
              ),
              onTap: () {
                Navigator.of(ctx).pop();
                _showEditMetadataDialog(context, book, palette);
              },
            ),
            ListTile(
              key: const ValueKey('book_action_compact_pdf'),
              leading: Icon(Icons.compress_rounded, color: palette.accent),
              title: Text(
                'Compact Original PDF',
                style: TextStyle(color: palette.foreground),
              ),
              subtitle: Text(
                _sourcePdfSizeSubtitle(book),
                style: TextStyle(
                  color: palette.mutedForeground,
                  fontSize: 11.5,
                ),
              ),
              onTap: () {
                Navigator.of(ctx).pop();
                _compactBookSourcePdf(context, book);
              },
            ),
            ListTile(
              key: const ValueKey('book_action_export_epub'),
              leading: Icon(Icons.book_outlined, color: palette.accent),
              title: Text(
                'Export Clean EPUB 3',
                style: TextStyle(color: palette.foreground),
              ),
              onTap: () async {
                Navigator.of(ctx).pop();
                try {
                  final res = await controller.exportEpub(book);
                  await Share.shareXFiles([XFile(res.outputPath)]);
                } catch (e) {
                  if (context.mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(
                      SnackBar(content: Text('EPUB export failed: $e')),
                    );
                  }
                }
              },
            ),
            ListTile(
              key: const ValueKey('book_action_export_md'),
              leading: Icon(Icons.notes_rounded, color: palette.accent),
              title: Text(
                'Export Highlights (.md)',
                style: TextStyle(color: palette.foreground),
              ),
              onTap: () async {
                Navigator.of(ctx).pop();
                try {
                  final res = await controller.exportMarkdown(book);
                  await Share.shareXFiles([XFile(res.outputPath)]);
                } catch (e) {
                  if (context.mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(
                      SnackBar(content: Text('Markdown export failed: $e')),
                    );
                  }
                }
              },
            ),
            ListTile(
              key: const ValueKey('book_action_delete'),
              leading: Icon(
                Icons.delete_outline_rounded,
                color: Colors.redAccent.shade200,
              ),
              title: Text(
                'Remove from Library',
                style: TextStyle(color: Colors.redAccent.shade200),
              ),
              onTap: () async {
                Navigator.of(ctx).pop();
                await controller.deleteBook(book.bookId);
              },
            ),
            const SizedBox(height: 8),
              ],
            ),
          ),
        ),
      ),
    );
  }

  String _sourcePdfSizeSubtitle(BookCatalogItem book) {
    final root = ref.read(libraryControllerProvider).valueOrNull?.booksRootDir;
    if (root == null) return 'Shrink source.pdf for X-Ray Peek (~150 DPI)';
    final file = File(p.join(root, book.bookId, 'source.pdf'));
    if (!file.existsSync()) return 'Original PDF not present on disk';
    final mb = file.lengthSync() / (1024 * 1024);
    return 'Currently ${mb.toStringAsFixed(1)} MB · shrinks for X-Ray Peek';
  }

  Future<void> _showEditMetadataDialog(
    BuildContext context,
    BookCatalogItem book,
    VellumThemePalette palette,
  ) async {
    final titleController = TextEditingController(text: book.title);
    final authorController = TextEditingController(text: book.author ?? '');
    try {
      final saved = await showDialog<bool>(
        context: context,
        builder: (dlgCtx) => AlertDialog(
          backgroundColor: palette.hudSurface,
          title: Text(
            'Edit Title & Author',
            style: TextStyle(color: palette.foreground),
          ),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              TextField(
                key: const ValueKey('edit_book_title_field'),
                controller: titleController,
                textCapitalization: TextCapitalization.words,
                style: TextStyle(color: palette.foreground),
                decoration: InputDecoration(
                  labelText: 'Title',
                  labelStyle: TextStyle(color: palette.mutedForeground),
                ),
              ),
              const SizedBox(height: 12),
              TextField(
                key: const ValueKey('edit_book_author_field'),
                controller: authorController,
                textCapitalization: TextCapitalization.words,
                style: TextStyle(color: palette.foreground),
                decoration: InputDecoration(
                  labelText: 'Author (optional)',
                  labelStyle: TextStyle(color: palette.mutedForeground),
                ),
              ),
            ],
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(dlgCtx).pop(false),
              child: const Text('Cancel'),
            ),
            FilledButton(
              key: const ValueKey('save_book_metadata_btn'),
              style: FilledButton.styleFrom(
                backgroundColor: palette.accent,
                foregroundColor: Colors.white,
              ),
              onPressed: () {
                if (titleController.text.trim().isEmpty) return;
                Navigator.of(dlgCtx).pop(true);
              },
              child: const Text('Save'),
            ),
          ],
        ),
      );
      if (saved == true && context.mounted) {
        await ref.read(libraryControllerProvider.notifier).updateBookMetadata(
              bookId: book.bookId,
              title: titleController.text,
              author: authorController.text,
            );
      }
    } finally {
      titleController.dispose();
      authorController.dispose();
    }
  }

  Future<void> _compactBookSourcePdf(
    BuildContext context,
    BookCatalogItem book,
  ) async {
    final messenger = ScaffoldMessenger.of(context);
    messenger.showSnackBar(
      SnackBar(
        content: Text('Compacting "${book.title}" source PDF…'),
        duration: const Duration(minutes: 2),
      ),
    );
    try {
      final res = await ref
          .read(libraryControllerProvider.notifier)
          .compactBookSourcePdf(book.bookId);
      messenger.hideCurrentSnackBar();
      final origMb = (res.originalBytes / (1024 * 1024)).toStringAsFixed(1);
      final newMb = (res.compactedBytes / (1024 * 1024)).toStringAsFixed(1);
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            res.replaced
                ? 'Compacted source PDF: $origMb MB → $newMb MB'
                : 'Kept original source PDF ($origMb MB is already smaller)',
          ),
        ),
      );
    } catch (e) {
      messenger.hideCurrentSnackBar();
      messenger.showSnackBar(
        SnackBar(content: Text('PDF compaction failed: $e')),
      );
    }
  }

  Future<void> _showCreateShelfDialog(
    BuildContext context,
    VellumThemePalette palette, {
    String? initialBookIdToAdd,
    List<String>? currentBookShelves,
  }) async {
    final nameController = TextEditingController();
    try {
      final createdName = await showDialog<String>(
        context: context,
        builder: (dlgCtx) => AlertDialog(
          backgroundColor: palette.hudSurface,
          title: Text(
            'New Shelf / Folder',
            style: TextStyle(color: palette.foreground),
          ),
          content: TextField(
            key: const ValueKey('new_shelf_name_field'),
            controller: nameController,
            autofocus: true,
            textCapitalization: TextCapitalization.words,
            style: TextStyle(color: palette.foreground),
            decoration: InputDecoration(
              hintText: 'e.g. Finance, ML Textbooks, Fiction…',
              hintStyle: TextStyle(color: palette.mutedForeground),
              labelText: 'Shelf Name',
              labelStyle: TextStyle(color: palette.mutedForeground),
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(dlgCtx).pop(),
              child: const Text('Cancel'),
            ),
            FilledButton(
              key: const ValueKey('confirm_create_shelf_btn'),
              style: FilledButton.styleFrom(
                backgroundColor: palette.accent,
                foregroundColor: Colors.white,
              ),
              onPressed: () {
                final clean = nameController.text.trim();
                if (clean.isEmpty) return;
                Navigator.of(dlgCtx).pop(clean);
              },
              child: const Text('Create'),
            ),
          ],
        ),
      );
      if (createdName != null && context.mounted) {
        final notifier = ref.read(libraryControllerProvider.notifier);
        if (initialBookIdToAdd != null) {
          final merged = <String>{
            ...?currentBookShelves,
            createdName,
          }.toList();
          await notifier.setBookShelves(initialBookIdToAdd, merged);
        } else {
          await notifier.createShelf(createdName);
        }
      }
    } finally {
      nameController.dispose();
    }
  }

  Future<void> _showRenameShelfDialog(
    BuildContext context,
    String oldName,
    VellumThemePalette palette,
  ) async {
    final nameController = TextEditingController(text: oldName);
    try {
      final nextName = await showDialog<String>(
        context: context,
        builder: (dlgCtx) => AlertDialog(
          backgroundColor: palette.hudSurface,
          title: Text(
            'Rename Shelf',
            style: TextStyle(color: palette.foreground),
          ),
          content: TextField(
            controller: nameController,
            autofocus: true,
            textCapitalization: TextCapitalization.words,
            style: TextStyle(color: palette.foreground),
            decoration: InputDecoration(
              labelText: 'Shelf Name',
              labelStyle: TextStyle(color: palette.mutedForeground),
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(dlgCtx).pop(),
              child: const Text('Cancel'),
            ),
            FilledButton(
              style: FilledButton.styleFrom(
                backgroundColor: palette.accent,
                foregroundColor: Colors.white,
              ),
              onPressed: () {
                final clean = nameController.text.trim();
                if (clean.isEmpty) return;
                Navigator.of(dlgCtx).pop(clean);
              },
              child: const Text('Rename'),
            ),
          ],
        ),
      );
      if (nextName != null && context.mounted) {
        try {
          await ref
              .read(libraryControllerProvider.notifier)
              .renameShelf(oldName, nextName);
        } catch (e) {
          if (context.mounted) {
            ScaffoldMessenger.of(context).showSnackBar(
              SnackBar(content: Text('Could not rename shelf: $e')),
            );
          }
        }
      }
    } finally {
      nameController.dispose();
    }
  }

  Future<void> _confirmDeleteShelfDialog(
    BuildContext context,
    String shelfName,
    VellumThemePalette palette,
  ) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (dlgCtx) => AlertDialog(
        backgroundColor: palette.hudSurface,
        title: Text(
          'Delete Shelf "$shelfName"?',
          style: TextStyle(color: palette.foreground),
        ),
        content: Text(
          'Books inside this shelf will stay in your Library.',
          style: TextStyle(color: palette.mutedForeground),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(dlgCtx).pop(false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: Colors.redAccent.shade200,
              foregroundColor: Colors.white,
            ),
            onPressed: () => Navigator.of(dlgCtx).pop(true),
            child: const Text('Delete'),
          ),
        ],
      ),
    );
    if (confirmed == true && context.mounted) {
      await ref.read(libraryControllerProvider.notifier).deleteShelf(shelfName);
    }
  }

  Future<void> _showShelfOptionsSheet(
    BuildContext context,
    ShelfSummary shelf,
    VellumThemePalette palette,
  ) {
    return showModalBottomSheet<void>(
      context: context,
      backgroundColor: palette.hudSurface,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(22)),
      ),
      builder: (ctx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const SizedBox(height: 10),
            ListTile(
              leading: Icon(Icons.folder_rounded, color: palette.accent),
              title: Text(
                shelf.name,
                style: TextStyle(
                  color: palette.foreground,
                  fontWeight: FontWeight.w700,
                ),
              ),
              subtitle: Text(
                '${shelf.bookCount} book${shelf.bookCount == 1 ? '' : 's'}',
                style: TextStyle(color: palette.mutedForeground, fontSize: 12),
              ),
            ),
            Divider(color: palette.mutedForeground.withValues(alpha: 0.16)),
            ListTile(
              leading: Icon(Icons.library_add_outlined, color: palette.accent),
              title: Text(
                'Add Books to Shelf',
                style: TextStyle(color: palette.foreground),
              ),
              onTap: () {
                Navigator.of(ctx).pop();
                _showAddBooksToShelfDialog(context, shelf.name, palette);
              },
            ),
            ListTile(
              leading: Icon(Icons.edit_outlined, color: palette.accent),
              title: Text(
                'Rename Shelf',
                style: TextStyle(color: palette.foreground),
              ),
              onTap: () {
                Navigator.of(ctx).pop();
                _showRenameShelfDialog(context, shelf.name, palette);
              },
            ),
            ListTile(
              leading: Icon(
                Icons.delete_outline_rounded,
                color: Colors.redAccent.shade200,
              ),
              title: Text(
                'Delete Shelf',
                style: TextStyle(color: Colors.redAccent.shade200),
              ),
              onTap: () {
                Navigator.of(ctx).pop();
                _confirmDeleteShelfDialog(context, shelf.name, palette);
              },
            ),
            const SizedBox(height: 8),
          ],
        ),
      ),
    );
  }

  Future<void> _showBookShelvesSheet(
    BuildContext context,
    BookCatalogItem book,
    VellumThemePalette palette,
  ) async {
    final state = ref.read(libraryControllerProvider).valueOrNull;
    if (state == null) return;
    final selected = <String>{...book.tags};
    final allShelfNames = <String>{
      for (final s in state.effectiveShelves) s.name,
      ...book.tags,
    }.toList()
      ..sort((a, b) => a.toLowerCase().compareTo(b.toLowerCase()));
    final newShelfCtrl = TextEditingController();

    try {
      final confirmed = await showModalBottomSheet<bool>(
        context: context,
        isScrollControlled: true,
        backgroundColor: palette.hudSurface,
        shape: const RoundedRectangleBorder(
          borderRadius: BorderRadius.vertical(top: Radius.circular(22)),
        ),
        builder: (ctx) => StatefulBuilder(
          builder: (ctx, setSheetState) => SafeArea(
            child: Padding(
              padding: EdgeInsets.fromLTRB(
                20,
                14,
                20,
                MediaQuery.viewInsetsOf(ctx).bottom + 18,
              ),
              child: ConstrainedBox(
                constraints: BoxConstraints(
                  maxHeight: MediaQuery.sizeOf(ctx).height * 0.72,
                ),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Center(
                      child: Container(
                        width: 38,
                        height: 4,
                        decoration: BoxDecoration(
                          color: palette.mutedForeground.withValues(alpha: 0.35),
                          borderRadius: BorderRadius.circular(2),
                        ),
                      ),
                    ),
                    const SizedBox(height: 12),
                    Text(
                      'Shelves for "${book.title}"',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        color: palette.foreground,
                        fontSize: 16.5,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    const SizedBox(height: 10),
                    Row(
                      children: [
                        Expanded(
                          child: TextField(
                            key: const ValueKey('inline_new_shelf_field'),
                            controller: newShelfCtrl,
                            textCapitalization: TextCapitalization.words,
                            style: TextStyle(color: palette.foreground),
                            decoration: InputDecoration(
                              hintText: 'Create new shelf…',
                              hintStyle:
                                  TextStyle(color: palette.mutedForeground),
                              isDense: true,
                              border: OutlineInputBorder(
                                borderRadius: BorderRadius.circular(12),
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(width: 8),
                        FilledButton(
                          key: const ValueKey('inline_add_shelf_btn'),
                          style: FilledButton.styleFrom(
                            backgroundColor: palette.accent,
                            foregroundColor: Colors.white,
                          ),
                          onPressed: () {
                            final name = newShelfCtrl.text.trim();
                            if (name.isEmpty) return;
                            setSheetState(() {
                              if (!allShelfNames.any(
                                (s) => s.toLowerCase() == name.toLowerCase(),
                              )) {
                                allShelfNames.add(name);
                                allShelfNames.sort(
                                  (a, b) => a
                                      .toLowerCase()
                                      .compareTo(b.toLowerCase()),
                                );
                              }
                              selected.add(name);
                              newShelfCtrl.clear();
                            });
                          },
                          child: const Text('Add'),
                        ),
                      ],
                    ),
                    const SizedBox(height: 8),
                    Flexible(
                      child: allShelfNames.isEmpty
                          ? Padding(
                              padding: const EdgeInsets.symmetric(vertical: 20),
                              child: Text(
                                'No shelves yet. Type a name above to create one.',
                                textAlign: TextAlign.center,
                                style: TextStyle(
                                  color: palette.mutedForeground,
                                  fontSize: 13,
                                ),
                              ),
                            )
                          : ListView(
                              shrinkWrap: true,
                              children: [
                                for (final shelfName in allShelfNames)
                                  CheckboxListTile(
                                    value: selected.any(
                                      (s) =>
                                          s.toLowerCase() ==
                                          shelfName.toLowerCase(),
                                    ),
                                    activeColor: palette.accent,
                                    title: Text(
                                      shelfName,
                                      style:
                                          TextStyle(color: palette.foreground),
                                    ),
                                    secondary: Icon(
                                      Icons.folder_outlined,
                                      color: palette.accent,
                                    ),
                                    onChanged: (checked) {
                                      setSheetState(() {
                                        selected.removeWhere(
                                          (s) =>
                                              s.toLowerCase() ==
                                              shelfName.toLowerCase(),
                                        );
                                        if (checked == true) {
                                          selected.add(shelfName);
                                        }
                                      });
                                    },
                                  ),
                              ],
                            ),
                    ),
                    const SizedBox(height: 10),
                    FilledButton(
                      key: const ValueKey('save_book_shelves_btn'),
                      style: FilledButton.styleFrom(
                        backgroundColor: palette.accent,
                        foregroundColor: Colors.white,
                      ),
                      onPressed: () => Navigator.of(ctx).pop(true),
                      child: const Text('Save Shelves'),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
      if (confirmed == true && context.mounted) {
        await ref
            .read(libraryControllerProvider.notifier)
            .setBookShelves(book.bookId, selected.toList());
      }
    } finally {
      newShelfCtrl.dispose();
    }
  }

  Future<void> _showAddBooksToShelfDialog(
    BuildContext context,
    String shelfName,
    VellumThemePalette palette,
  ) async {
    final state = ref.read(libraryControllerProvider).valueOrNull;
    if (state == null || state.books.isEmpty) return;
    final membership = <String, bool>{
      for (final b in state.books)
        b.bookId: b.tags.any((t) => t.toLowerCase() == shelfName.toLowerCase()),
    };

    final confirmed = await showModalBottomSheet<bool>(
      context: context,
      isScrollControlled: true,
      backgroundColor: palette.hudSurface,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(22)),
      ),
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setSheetState) => SafeArea(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(20, 14, 20, 18),
            child: ConstrainedBox(
              constraints: BoxConstraints(
                maxHeight: MediaQuery.sizeOf(ctx).height * 0.72,
              ),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text(
                    'Books in "$shelfName"',
                    style: TextStyle(
                      color: palette.foreground,
                      fontSize: 16.5,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                  const SizedBox(height: 8),
                  Flexible(
                    child: ListView(
                      shrinkWrap: true,
                      children: [
                        for (final b in state.books)
                          CheckboxListTile(
                            value: membership[b.bookId] ?? false,
                            activeColor: palette.accent,
                            title: Text(
                              b.title,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(color: palette.foreground),
                            ),
                            subtitle: b.author != null
                                ? Text(
                                    b.author!,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      color: palette.mutedForeground,
                                      fontSize: 12,
                                    ),
                                  )
                                : null,
                            onChanged: (val) => setSheetState(
                              () => membership[b.bookId] = val == true,
                            ),
                          ),
                      ],
                    ),
                  ),
                  const SizedBox(height: 10),
                  FilledButton(
                    style: FilledButton.styleFrom(
                      backgroundColor: palette.accent,
                      foregroundColor: Colors.white,
                    ),
                    onPressed: () => Navigator.of(ctx).pop(true),
                    child: const Text('Update Shelf'),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );

    if (confirmed == true && context.mounted) {
      final notifier = ref.read(libraryControllerProvider.notifier);
      for (final b in state.books) {
        final shouldHave = membership[b.bookId] ?? false;
        final currentlyHas =
            b.tags.any((t) => t.toLowerCase() == shelfName.toLowerCase());
        if (shouldHave == currentlyHas) continue;
        final nextTags = b.tags
            .where((t) => t.toLowerCase() != shelfName.toLowerCase())
            .toList();
        if (shouldHave) {
          nextTags.add(shelfName);
        }
        await notifier.setBookShelves(b.bookId, nextTags);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final asyncState = ref.watch(libraryControllerProvider);
    final palette = ref.watch(typographyProvider).palette;
    final annotationCount = asyncState.valueOrNull?.annotations.length ?? 0;

    return Scaffold(
      backgroundColor: palette.background,
      floatingActionButton: _selectedTabIndex == 0
          ? FloatingActionButton.extended(
              key: const ValueKey('import_pdf_fab'),
              backgroundColor: palette.accent,
              foregroundColor: Colors.white,
              onPressed: _pickAndImportPdfs,
              icon: const Icon(Icons.add_rounded),
              label: const Text('Import PDF'),
            )
          : null,
      bottomNavigationBar: NavigationBar(
        key: const ValueKey('vellum_bottom_nav'),
        selectedIndex: _selectedTabIndex,
        backgroundColor: palette.hudSurface,
        indicatorColor: palette.accent.withValues(alpha: 0.16),
        onDestinationSelected: (idx) => setState(() => _selectedTabIndex = idx),
        destinations: [
          NavigationDestination(
            icon: Icon(
              Icons.collections_bookmark_outlined,
              color: palette.mutedForeground,
            ),
            selectedIcon: Icon(
              Icons.collections_bookmark,
              color: palette.accent,
            ),
            label: 'Library',
          ),
          NavigationDestination(
            icon: Badge(
              isLabelVisible: annotationCount > 0,
              label: Text('$annotationCount'),
              backgroundColor: palette.accent,
              child: Icon(
                Icons.bookmarks_outlined,
                color: palette.mutedForeground,
              ),
            ),
            selectedIcon: Badge(
              isLabelVisible: annotationCount > 0,
              label: Text('$annotationCount'),
              backgroundColor: palette.accent,
              child: Icon(
                Icons.bookmarks,
                color: palette.accent,
              ),
            ),
            label: 'Notes',
          ),
        ],
      ),
      body: asyncState.when(
        loading: () => Center(
          child: CircularProgressIndicator(color: palette.accent),
        ),
        error: (err, _) => Center(
          child: Text(
            'Unable to load library: $err',
            style: TextStyle(color: palette.foreground),
          ),
        ),
        data: (state) {
          if (_selectedTabIndex == 1) {
            final controller = ref.read(libraryControllerProvider.notifier);
            return HighlightsLibraryView(
              annotations: state.annotations,
              books: state.books,
              palette: palette,
              onOpenAnnotation: (bookId, anchor) =>
                  _openBook(context, bookId, anchor: anchor),
              onUpdateAnnotation: controller.updateAnnotationNoteAndColor,
              onDeleteAnnotation: controller.deleteAnnotation,
            );
          }

          final width = MediaQuery.sizeOf(context).width;
          final crossAxisCount = width >= 960
              ? 4
              : width >= 640
                  ? 3
                  : 2;
          final readingNow = state.readingNowBooks;
          final otherBooks = state.bookshelfOtherBooks;
          final shelves = state.effectiveShelves;
          final isViewingShelf = state.selectedTag != null;
          final totalOtherGridCount =
              (isViewingShelf ? 0 : state.activeImports.length) +
                  otherBooks.length;

          return CustomScrollView(
            slivers: [
              SliverAppBar(
                pinned: true,
                backgroundColor: palette.background,
                foregroundColor: palette.foreground,
                title: Text(
                  'Vellum',
                  style: TextStyle(
                    fontWeight: FontWeight.w800,
                    letterSpacing: -0.4,
                    color: palette.foreground,
                  ),
                ),
                actions: [
                  IconButton(
                    key: const ValueKey('library_search_btn'),
                    icon: const Icon(Icons.search_rounded),
                    tooltip: 'Search Library',
                    onPressed: () => showGlobalSearchSheet(
                      context: context,
                      palette: palette,
                      onSelectHit: (bookId, anchor) =>
                          _openBook(context, bookId, anchor: anchor),
                    ),
                  ),
                  PopupMenuButton<LibrarySortMode>(
                    icon: const Icon(Icons.sort_rounded),
                    initialValue: state.sortMode,
                    onSelected: ref
                        .read(libraryControllerProvider.notifier)
                        .setSortMode,
                    itemBuilder: (_) => const [
                      PopupMenuItem(
                        value: LibrarySortMode.recent,
                        child: Text('Recent'),
                      ),
                      PopupMenuItem(
                        value: LibrarySortMode.title,
                        child: Text('Title'),
                      ),
                      PopupMenuItem(
                        value: LibrarySortMode.progress,
                        child: Text('Progress'),
                      ),
                    ],
                  ),
                ],
              ),

              // Shelves / Folders bar
              if (state.books.isNotEmpty || shelves.isNotEmpty)
                SliverToBoxAdapter(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Padding(
                        padding: const EdgeInsets.fromLTRB(16, 4, 12, 6),
                        child: Row(
                          mainAxisAlignment: MainAxisAlignment.spaceBetween,
                          children: [
                            Text(
                              'Shelves',
                              style: TextStyle(
                                color: palette.foreground,
                                fontSize: 15,
                                fontWeight: FontWeight.w800,
                                letterSpacing: -0.2,
                              ),
                            ),
                            TextButton.icon(
                              key: const ValueKey('create_shelf_btn'),
                              style: TextButton.styleFrom(
                                visualDensity: VisualDensity.compact,
                                foregroundColor: palette.accent,
                              ),
                              onPressed: () =>
                                  _showCreateShelfDialog(context, palette),
                              icon: const Icon(
                                Icons.create_new_folder_outlined,
                                size: 17,
                              ),
                              label: const Text(
                                'New Shelf',
                                style: TextStyle(
                                  fontSize: 12.5,
                                  fontWeight: FontWeight.w700,
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                      SizedBox(
                        height: 44,
                        child: ListView(
                          scrollDirection: Axis.horizontal,
                          padding: const EdgeInsets.symmetric(horizontal: 16),
                          children: [
                            Padding(
                              padding: const EdgeInsets.only(right: 8),
                              child: _ShelfFolderChip(
                                label: 'All Books',
                                count: state.books.length,
                                selected: state.selectedTag == null,
                                palette: palette,
                                isAllBooks: true,
                                onTap: () => ref
                                    .read(libraryControllerProvider.notifier)
                                    .setSelectedTag(null),
                              ),
                            ),
                            for (final shelf in shelves)
                              Padding(
                                padding: const EdgeInsets.only(right: 8),
                                child: _ShelfFolderChip(
                                  label: shelf.name,
                                  count: shelf.bookCount,
                                  selected: state.selectedTag?.toLowerCase() ==
                                      shelf.name.toLowerCase(),
                                  palette: palette,
                                  onTap: () => ref
                                      .read(libraryControllerProvider.notifier)
                                      .setSelectedTag(shelf.name),
                                  onLongPress: () => _showShelfOptionsSheet(
                                    context,
                                    shelf,
                                    palette,
                                  ),
                                ),
                              ),
                          ],
                        ),
                      ),
                      if (isViewingShelf)
                        Padding(
                          padding: const EdgeInsets.fromLTRB(16, 10, 16, 0),
                          child: Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 12,
                              vertical: 6,
                            ),
                            decoration: BoxDecoration(
                              color: palette.hudSurface,
                              borderRadius: BorderRadius.circular(12),
                              border: Border.all(
                                color: palette.mutedForeground
                                    .withValues(alpha: 0.16),
                              ),
                            ),
                            child: Row(
                              children: [
                                Icon(
                                  Icons.folder_open_rounded,
                                  size: 18,
                                  color: palette.accent,
                                ),
                                const SizedBox(width: 8),
                                Expanded(
                                  child: Text(
                                    state.selectedTag!,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      color: palette.foreground,
                                      fontWeight: FontWeight.w700,
                                      fontSize: 13.5,
                                    ),
                                  ),
                                ),
                                TextButton(
                                  onPressed: () => _showAddBooksToShelfDialog(
                                    context,
                                    state.selectedTag!,
                                    palette,
                                  ),
                                  style: TextButton.styleFrom(
                                    visualDensity: VisualDensity.compact,
                                    foregroundColor: palette.accent,
                                  ),
                                  child: const Text('Add Books'),
                                ),
                                IconButton(
                                  tooltip: 'Rename Shelf',
                                  visualDensity: VisualDensity.compact,
                                  icon: Icon(
                                    Icons.edit_outlined,
                                    size: 18,
                                    color: palette.mutedForeground,
                                  ),
                                  onPressed: () => _showRenameShelfDialog(
                                    context,
                                    state.selectedTag!,
                                    palette,
                                  ),
                                ),
                                IconButton(
                                  tooltip: 'Delete Shelf',
                                  visualDensity: VisualDensity.compact,
                                  icon: Icon(
                                    Icons.delete_outline_rounded,
                                    size: 18,
                                    color: Colors.redAccent.shade200,
                                  ),
                                  onPressed: () => _confirmDeleteShelfDialog(
                                    context,
                                    state.selectedTag!,
                                    palette,
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                    ],
                  ),
                ),

              // Separate "Reading Now" section
              if (readingNow.isNotEmpty) ...[
                SliverToBoxAdapter(
                  child: Padding(
                    padding: const EdgeInsets.fromLTRB(16, 14, 16, 8),
                    child: Row(
                      children: [
                        Text(
                          'Reading Now',
                          key: const ValueKey('section_reading_now'),
                          style: TextStyle(
                            color: palette.foreground,
                            fontSize: 16,
                            fontWeight: FontWeight.w800,
                            letterSpacing: -0.2,
                          ),
                        ),
                        const SizedBox(width: 8),
                        Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 8,
                            vertical: 2,
                          ),
                          decoration: BoxDecoration(
                            color: palette.accent.withValues(alpha: 0.14),
                            borderRadius: BorderRadius.circular(10),
                          ),
                          child: Text(
                            '${readingNow.length}',
                            style: TextStyle(
                              color: palette.accent,
                              fontSize: 11.5,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
                SliverToBoxAdapter(
                  child: SizedBox(
                    height: 148,
                    child: ListView.separated(
                      scrollDirection: Axis.horizontal,
                      padding: const EdgeInsets.symmetric(horizontal: 16),
                      itemCount: readingNow.length,
                      separatorBuilder: (_, __) => const SizedBox(width: 12),
                      itemBuilder: (context, index) {
                        final book = readingNow[index];
                        return SizedBox(
                          width: 280,
                          child: _ContinueReadingHeroCard(
                            book: book,
                            booksRootDir: state.booksRootDir,
                            palette: palette,
                            onTap: () => _openBook(context, book.bookId),
                            onLongPress: () =>
                                _showBookActionsSheet(context, book, palette),
                          ),
                        );
                      },
                    ),
                  ),
                ),
              ],

              // Separate "Other PDFs" / "Bookshelf" section
              if (totalOtherGridCount > 0)
                SliverToBoxAdapter(
                  child: Padding(
                    padding: const EdgeInsets.fromLTRB(16, 16, 16, 2),
                    child: Row(
                      children: [
                        Text(
                          isViewingShelf
                              ? 'Books in "${state.selectedTag}"'
                              : (readingNow.isNotEmpty
                                  ? 'Other PDFs'
                                  : 'Bookshelf'),
                          key: const ValueKey('section_other_pdfs'),
                          style: TextStyle(
                            color: palette.foreground,
                            fontSize: 16,
                            fontWeight: FontWeight.w800,
                            letterSpacing: -0.2,
                          ),
                        ),
                        const SizedBox(width: 8),
                        Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 8,
                            vertical: 2,
                          ),
                          decoration: BoxDecoration(
                            color: palette.hudSurface,
                            borderRadius: BorderRadius.circular(10),
                            border: Border.all(
                              color: palette.mutedForeground
                                  .withValues(alpha: 0.2),
                            ),
                          ),
                          child: Text(
                            '$totalOtherGridCount',
                            style: TextStyle(
                              color: palette.mutedForeground,
                              fontSize: 11.5,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),

              if (state.books.isEmpty && state.activeImports.isEmpty)
                SliverFillRemaining(
                  hasScrollBody: false,
                  child: Center(
                    child: Padding(
                      padding: const EdgeInsets.all(32),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Icon(
                            Icons.menu_book_outlined,
                            size: 52,
                            color: palette.mutedForeground,
                          ),
                          const SizedBox(height: 12),
                          Text(
                            'Your offline shelf is empty',
                            style: TextStyle(
                              color: palette.foreground,
                              fontSize: 17,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                          const SizedBox(height: 6),
                          Text(
                            'Tap Import PDF or share any PDF directly into Vellum.',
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
              else if (totalOtherGridCount == 0 && isViewingShelf)
                SliverFillRemaining(
                  hasScrollBody: false,
                  child: Center(
                    child: Padding(
                      padding: const EdgeInsets.all(32),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Icon(
                            Icons.folder_open_outlined,
                            size: 48,
                            color: palette.mutedForeground,
                          ),
                          const SizedBox(height: 10),
                          Text(
                            'No books in "${state.selectedTag}" yet',
                            style: TextStyle(
                              color: palette.foreground,
                              fontSize: 16,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                          const SizedBox(height: 12),
                          FilledButton.tonalIcon(
                            onPressed: () => _showAddBooksToShelfDialog(
                              context,
                              state.selectedTag!,
                              palette,
                            ),
                            icon: const Icon(Icons.library_add_outlined),
                            label: const Text('Add Books to Shelf'),
                          ),
                        ],
                      ),
                    ),
                  ),
                )
              else if (totalOtherGridCount > 0)
                SliverPadding(
                  padding: const EdgeInsets.fromLTRB(16, 12, 16, 96),
                  sliver: SliverGrid(
                    gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
                      crossAxisCount: crossAxisCount,
                      mainAxisSpacing: 16,
                      crossAxisSpacing: 14,
                      childAspectRatio: 0.60,
                    ),
                    delegate: SliverChildBuilderDelegate(
                      (context, index) {
                        final importCount =
                            isViewingShelf ? 0 : state.activeImports.length;
                        if (index < importCount) {
                          return _ImportingBookCard(
                            job: state.activeImports[index],
                            palette: palette,
                          );
                        }
                        final book = otherBooks[index - importCount];
                        return _BookGridCard(
                          book: book,
                          booksRootDir: state.booksRootDir,
                          palette: palette,
                          onTap: () => _openBook(context, book.bookId),
                          onLongPress: () =>
                              _showBookActionsSheet(context, book, palette),
                        );
                      },
                      childCount: totalOtherGridCount,
                    ),
                  ),
                )
              else
                const SliverPadding(padding: EdgeInsets.only(bottom: 96)),
            ],
          );
        },
      ),
    );
  }
}

class _ShelfFolderChip extends StatelessWidget {
  final String label;
  final int count;
  final bool selected;
  final bool isAllBooks;
  final VellumThemePalette palette;
  final VoidCallback onTap;
  final VoidCallback? onLongPress;

  const _ShelfFolderChip({
    required this.label,
    required this.count,
    required this.selected,
    required this.palette,
    required this.onTap,
    this.isAllBooks = false,
    this.onLongPress,
  });

  @override
  Widget build(BuildContext context) {
    return Material(
      color: selected
          ? palette.accent.withValues(alpha: 0.16)
          : palette.hudSurface,
      borderRadius: BorderRadius.circular(14),
      child: InkWell(
        borderRadius: BorderRadius.circular(14),
        onTap: onTap,
        onLongPress: onLongPress,
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(14),
            border: Border.all(
              color: selected
                  ? palette.accent
                  : palette.mutedForeground.withValues(alpha: 0.2),
            ),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(
                isAllBooks
                    ? Icons.auto_stories_outlined
                    : (selected ? Icons.folder_rounded : Icons.folder_outlined),
                size: 16,
                color: selected ? palette.accent : palette.mutedForeground,
              ),
              const SizedBox(width: 6),
              Text(
                label,
                style: TextStyle(
                  color: selected ? palette.accent : palette.foreground,
                  fontSize: 13,
                  fontWeight: selected ? FontWeight.w700 : FontWeight.w600,
                ),
              ),
              const SizedBox(width: 6),
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 1),
                decoration: BoxDecoration(
                  color: selected
                      ? palette.accent.withValues(alpha: 0.18)
                      : palette.background,
                  borderRadius: BorderRadius.circular(8),
                ),
                child: Text(
                  '$count',
                  style: TextStyle(
                    color: selected ? palette.accent : palette.mutedForeground,
                    fontSize: 11,
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _ContinueReadingHeroCard extends StatelessWidget {
  final BookCatalogItem book;
  final String booksRootDir;
  final VellumThemePalette palette;
  final VoidCallback onTap;
  final VoidCallback? onLongPress;

  const _ContinueReadingHeroCard({
    required this.book,
    required this.booksRootDir,
    required this.palette,
    required this.onTap,
    this.onLongPress,
  });

  @override
  Widget build(BuildContext context) {
    final coverFile = book.coverRelPath != null
        ? File(p.join(booksRootDir, book.bookId, book.coverRelPath!))
        : null;
    final hasCover = coverFile != null && coverFile.existsSync();

    return Material(
      color: palette.hudSurface,
      borderRadius: BorderRadius.circular(18),
      child: InkWell(
        borderRadius: BorderRadius.circular(18),
        onTap: onTap,
        onLongPress: onLongPress,
        child: Container(
          padding: const EdgeInsets.all(12),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(18),
            border: Border.all(
              color: palette.mutedForeground.withValues(alpha: 0.16),
            ),
          ),
          child: Row(
            children: [
              ClipRRect(
                borderRadius: BorderRadius.circular(10),
                child: SizedBox(
                  width: 68,
                  height: 100,
                  child: hasCover
                      ? Image(
                          image: ResizeImage(
                            FileImage(coverFile),
                            width: 360,
                          ),
                          fit: BoxFit.cover,
                        )
                      : _FallbackCoverArt(title: book.title, palette: palette),
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      'CONTINUE READING',
                      style: TextStyle(
                        color: palette.accent,
                        fontSize: 10,
                        fontWeight: FontWeight.w800,
                        letterSpacing: 0.8,
                      ),
                    ),
                    const SizedBox(height: 3),
                    Text(
                      book.title,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        color: palette.foreground,
                        fontSize: 15,
                        fontWeight: FontWeight.w700,
                        height: 1.18,
                      ),
                    ),
                    if (book.author != null) ...[
                      const SizedBox(height: 2),
                      Text(
                        book.author!,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          color: palette.mutedForeground,
                          fontSize: 12,
                        ),
                      ),
                    ],
                    const Spacer(),
                    ClipRRect(
                      borderRadius: BorderRadius.circular(4),
                      child: LinearProgressIndicator(
                        value: book.progressRatio.clamp(0.0, 1.0),
                        minHeight: 5,
                        backgroundColor:
                            palette.mutedForeground.withValues(alpha: 0.2),
                        color: palette.accent,
                      ),
                    ),
                    const SizedBox(height: 4),
                    Text(
                      '${(book.progressRatio * 100).round()}% completed',
                      style: TextStyle(
                        color: palette.mutedForeground,
                        fontSize: 11,
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _ImportingBookCard extends StatelessWidget {
  final ActiveImportJob job;
  final VellumThemePalette palette;

  const _ImportingBookCard({
    required this.job,
    required this.palette,
  });

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: palette.hudSurface,
        borderRadius: BorderRadius.circular(14),
        border: Border.all(
          color: palette.accent.withValues(alpha: 0.45),
        ),
      ),
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          SizedBox(
            width: 44,
            height: 44,
            child: CircularProgressIndicator(
              value: job.progressFraction > 0 ? job.progressFraction : null,
              strokeWidth: 3.5,
              color: palette.accent,
              backgroundColor: palette.mutedForeground.withValues(alpha: 0.2),
            ),
          ),
          const SizedBox(height: 12),
          Text(
            job.fileName,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            textAlign: TextAlign.center,
            style: TextStyle(
              color: palette.foreground,
              fontSize: 12.5,
              fontWeight: FontWeight.w600,
            ),
          ),
          const SizedBox(height: 4),
          Text(
            job.error != null
                ? 'Import failed'
                : job.totalPages > 0
                    ? '${job.stage} (${job.currentPage}/${job.totalPages})'
                    : job.stage,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              color: job.error != null
                  ? Colors.redAccent
                  : palette.mutedForeground,
              fontSize: 11,
            ),
          ),
        ],
      ),
    );
  }
}

class _BookGridCard extends StatelessWidget {
  final BookCatalogItem book;
  final String booksRootDir;
  final VellumThemePalette palette;
  final VoidCallback onTap;
  final VoidCallback onLongPress;

  const _BookGridCard({
    required this.book,
    required this.booksRootDir,
    required this.palette,
    required this.onTap,
    required this.onLongPress,
  });

  @override
  Widget build(BuildContext context) {
    final coverFile = book.coverRelPath != null
        ? File(p.join(booksRootDir, book.bookId, book.coverRelPath!))
        : null;
    final hasCover = coverFile != null && coverFile.existsSync();

    return GestureDetector(
      onTap: onTap,
      onLongPress: onLongPress,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Expanded(
            child: Container(
              width: double.infinity,
              decoration: BoxDecoration(
                borderRadius: BorderRadius.circular(12),
                boxShadow: [
                  BoxShadow(
                    color: Colors.black.withValues(alpha: 0.14),
                    blurRadius: 10,
                    offset: const Offset(0, 4),
                  ),
                ],
              ),
              child: ClipRRect(
                borderRadius: BorderRadius.circular(12),
                child: Stack(
                  fit: StackFit.expand,
                  children: [
                    if (hasCover)
                      Image(
                        image: ResizeImage(FileImage(coverFile), width: 360),
                        fit: BoxFit.cover,
                      )
                    else
                      _FallbackCoverArt(title: book.title, palette: palette),
                    if (book.tags.isNotEmpty)
                      Positioned(
                        left: 6,
                        top: 6,
                        child: Container(
                          constraints: const BoxConstraints(maxWidth: 120),
                          padding: const EdgeInsets.symmetric(
                            horizontal: 6,
                            vertical: 2,
                          ),
                          decoration: BoxDecoration(
                            color: Colors.black.withValues(alpha: 0.68),
                            borderRadius: BorderRadius.circular(8),
                          ),
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              const Icon(
                                Icons.folder_rounded,
                                size: 10,
                                color: Colors.white,
                              ),
                              const SizedBox(width: 3),
                              Flexible(
                                child: Text(
                                  book.tags.length > 1
                                      ? '${book.tags.first} +${book.tags.length - 1}'
                                      : book.tags.first,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: const TextStyle(
                                    color: Colors.white,
                                    fontSize: 9.5,
                                    fontWeight: FontWeight.w700,
                                  ),
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    if (book.progressRatio > 0.0)
                      Positioned(
                        right: 6,
                        bottom: 6,
                        child: Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 6,
                            vertical: 2,
                          ),
                          decoration: BoxDecoration(
                            color: Colors.black.withValues(alpha: 0.72),
                            borderRadius: BorderRadius.circular(8),
                          ),
                          child: Text(
                            '${(book.progressRatio * 100).round()}%',
                            style: const TextStyle(
                              color: Colors.white,
                              fontSize: 10,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            ),
          ),
          const SizedBox(height: 7),
          Text(
            book.title,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              color: palette.foreground,
              fontSize: 13,
              fontWeight: FontWeight.w700,
              height: 1.2,
            ),
          ),
          if (book.author != null && book.author!.isNotEmpty)
            Text(
              book.author!,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                color: palette.mutedForeground,
                fontSize: 11,
              ),
            ),
        ],
      ),
    );
  }
}

class _FallbackCoverArt extends StatelessWidget {
  final String title;
  final VellumThemePalette palette;

  const _FallbackCoverArt({required this.title, required this.palette});

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(10),
      color: palette.footnotePill,
      alignment: Alignment.center,
      child: Text(
        title,
        maxLines: 4,
        overflow: TextOverflow.ellipsis,
        textAlign: TextAlign.center,
        style: TextStyle(
          color: palette.foreground,
          fontSize: 12.5,
          fontWeight: FontWeight.w700,
        ),
      ),
    );
  }
}
