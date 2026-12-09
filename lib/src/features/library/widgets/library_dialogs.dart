import 'dart:io';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:path/path.dart' as p;
import 'package:share_plus/share_plus.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/library/state/library_controller.dart';
import 'package:vellum/src/rust/storage/catalog.dart';

Future<T?> _showVellumSheet<T>({
  required BuildContext context,
  required VellumThemePalette palette,
  required WidgetBuilder builder,
}) =>
    showModalBottomSheet<T>(
      context: context,
      isScrollControlled: true,
      backgroundColor: palette.hudSurface,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(22)),
      ),
      builder: (ctx) => SafeArea(
        child: ConstrainedBox(
          constraints:
              BoxConstraints(maxHeight: MediaQuery.sizeOf(ctx).height * 0.85),
          child: builder(ctx),
        ),
      ),
    );

Widget _sheetHandle(VellumThemePalette palette) => Center(
      child: Container(
        width: 38,
        height: 4,
        margin: const EdgeInsets.only(top: 10, bottom: 8),
        decoration: BoxDecoration(
          color: palette.mutedForeground.withValues(alpha: 0.35),
          borderRadius: BorderRadius.circular(2),
        ),
      ),
    );

Future<String?> promptSingleLineTextDialog({
  required BuildContext context,
  required VellumThemePalette palette,
  required String title,
  required String labelText,
  required String confirmLabel,
  String initialValue = '',
  String? hintText,
  Key? fieldKey,
  Key? confirmKey,
}) async {
  final ctrl = TextEditingController(text: initialValue);
  try {
    return await showDialog<String>(
      context: context,
      builder: (dlgCtx) => AlertDialog(
        backgroundColor: palette.hudSurface,
        title: Text(title, style: TextStyle(color: palette.foreground)),
        content: TextField(
          key: fieldKey,
          controller: ctrl,
          autofocus: true,
          textCapitalization: TextCapitalization.words,
          style: TextStyle(color: palette.foreground),
          decoration: InputDecoration(
            hintText: hintText,
            hintStyle: TextStyle(color: palette.mutedForeground),
            labelText: labelText,
            labelStyle: TextStyle(color: palette.mutedForeground),
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(dlgCtx).pop(),
            child: const Text('Cancel'),
          ),
          FilledButton(
            key: confirmKey,
            style: FilledButton.styleFrom(
              backgroundColor: palette.accent,
              foregroundColor: Colors.white,
            ),
            onPressed: () {
              final clean = ctrl.text.trim();
              if (clean.isNotEmpty) Navigator.of(dlgCtx).pop(clean);
            },
            child: Text(confirmLabel),
          ),
        ],
      ),
    );
  } finally {
    ctrl.dispose();
  }
}

Future<void> showCreateShelfDialog(
  BuildContext context,
  WidgetRef ref,
  VellumThemePalette palette,
) async {
  final name = await promptSingleLineTextDialog(
    context: context,
    palette: palette,
    title: 'New Shelf / Folder',
    labelText: 'Shelf Name',
    hintText: 'e.g. Finance, ML Textbooks, Fiction…',
    confirmLabel: 'Create',
    fieldKey: const ValueKey('new_shelf_name_field'),
    confirmKey: const ValueKey('confirm_create_shelf_btn'),
  );
  if (name != null && context.mounted) {
    await ref.read(libraryControllerProvider.notifier).createShelf(name);
  }
}

Future<void> showRenameShelfDialog(
  BuildContext context,
  WidgetRef ref,
  String oldName,
  VellumThemePalette palette,
) async {
  final nextName = await promptSingleLineTextDialog(
    context: context,
    palette: palette,
    title: 'Rename Shelf',
    labelText: 'Shelf Name',
    confirmLabel: 'Rename',
    initialValue: oldName,
  );
  if (nextName == null || !context.mounted) return;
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

Future<void> confirmDeleteShelfDialog(
  BuildContext context,
  WidgetRef ref,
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

Future<void> showShelfOptionsSheet(
  BuildContext context,
  WidgetRef ref,
  ShelfSummary shelf,
  VellumThemePalette palette,
) =>
    _showVellumSheet<void>(
      context: context,
      palette: palette,
      builder: (ctx) => Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          _sheetHandle(palette),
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
              showAddBooksToShelfDialog(context, ref, shelf.name, palette);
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
              showRenameShelfDialog(context, ref, shelf.name, palette);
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
              confirmDeleteShelfDialog(context, ref, shelf.name, palette);
            },
          ),
          const SizedBox(height: 8),
        ],
      ),
    );

Future<void> showBookActionsSheet(
  BuildContext context,
  WidgetRef ref,
  BookCatalogItem book,
  VellumThemePalette palette,
) {
  final controller = ref.read(libraryControllerProvider.notifier);
  final root = ref.read(libraryControllerProvider).valueOrNull?.booksRootDir;
  final pdfSubtitle = () {
    if (root == null) return 'Shrink source.pdf for X-Ray Peek (~150 DPI)';
    final file = File(p.join(root, book.bookId, 'source.pdf'));
    if (!file.existsSync()) return 'Original PDF not present on disk';
    final mb = (file.lengthSync() / (1024 * 1024)).toStringAsFixed(1);
    return 'Currently $mb MB · shrinks for X-Ray Peek';
  }();

  Future<void> runExport(
    String kindLabel,
    Future<String> Function() action,
  ) async {
    try {
      final path = await action();
      await Share.shareXFiles([XFile(path)]);
    } catch (e) {
      if (context.mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text('$kindLabel export failed: $e')),
        );
      }
    }
  }

  return _showVellumSheet<void>(
    context: context,
    palette: palette,
    builder: (ctx) => SingleChildScrollView(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          _sheetHandle(palette),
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
              style: TextStyle(color: palette.mutedForeground, fontSize: 12),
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
              book.tags.isEmpty ? 'Not in any shelf' : book.tags.join(' · '),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(color: palette.mutedForeground, fontSize: 11.5),
            ),
            onTap: () {
              Navigator.of(ctx).pop();
              showBookShelvesSheet(context, ref, book, palette);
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
              _showEditMetadataDialog(context, ref, book, palette);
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
              pdfSubtitle,
              style: TextStyle(color: palette.mutedForeground, fontSize: 11.5),
            ),
            onTap: () {
              Navigator.of(ctx).pop();
              _compactBookSourcePdf(context, ref, book);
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
              await runExport(
                'EPUB',
                () async => (await controller.exportEpub(book)).outputPath,
              );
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
              await runExport(
                'Markdown',
                () async => (await controller.exportMarkdown(book)).outputPath,
              );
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
  );
}

Future<void> _showEditMetadataDialog(
  BuildContext context,
  WidgetRef ref,
  BookCatalogItem book,
  VellumThemePalette palette,
) async {
  final titleCtrl = TextEditingController(text: book.title);
  final authorCtrl = TextEditingController(text: book.author ?? '');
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
              controller: titleCtrl,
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
              controller: authorCtrl,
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
              if (titleCtrl.text.trim().isNotEmpty) {
                Navigator.of(dlgCtx).pop(true);
              }
            },
            child: const Text('Save'),
          ),
        ],
      ),
    );
    if (saved == true && context.mounted) {
      await ref.read(libraryControllerProvider.notifier).updateBookMetadata(
            bookId: book.bookId,
            title: titleCtrl.text,
            author: authorCtrl.text,
          );
    }
  } finally {
    titleCtrl.dispose();
    authorCtrl.dispose();
  }
}

Future<void> _compactBookSourcePdf(
  BuildContext context,
  WidgetRef ref,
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

Future<void> showBookShelvesSheet(
  BuildContext context,
  WidgetRef ref,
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
    final confirmed = await _showVellumSheet<bool>(
      context: context,
      palette: palette,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setSheetState) => Padding(
          padding: EdgeInsets.fromLTRB(
            20,
            6,
            20,
            MediaQuery.viewInsetsOf(ctx).bottom + 18,
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              _sheetHandle(palette),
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
                        hintStyle: TextStyle(color: palette.mutedForeground),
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
                            (a, b) =>
                                a.toLowerCase().compareTo(b.toLowerCase()),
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
                                    s.toLowerCase() == shelfName.toLowerCase(),
                              ),
                              activeColor: palette.accent,
                              title: Text(
                                shelfName,
                                style: TextStyle(color: palette.foreground),
                              ),
                              secondary: Icon(
                                Icons.folder_outlined,
                                color: palette.accent,
                              ),
                              onChanged: (checked) => setSheetState(() {
                                selected.removeWhere(
                                  (s) =>
                                      s.toLowerCase() ==
                                      shelfName.toLowerCase(),
                                );
                                if (checked == true) selected.add(shelfName);
                              }),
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

Future<void> showAddBooksToShelfDialog(
  BuildContext context,
  WidgetRef ref,
  String shelfName,
  VellumThemePalette palette,
) async {
  final state = ref.read(libraryControllerProvider).valueOrNull;
  if (state == null || state.books.isEmpty) return;
  final membership = <String, bool>{
    for (final b in state.books)
      b.bookId: b.tags.any((t) => t.toLowerCase() == shelfName.toLowerCase()),
  };

  final confirmed = await _showVellumSheet<bool>(
    context: context,
    palette: palette,
    builder: (ctx) => StatefulBuilder(
      builder: (ctx, setSheetState) => Padding(
        padding: const EdgeInsets.fromLTRB(20, 14, 20, 18),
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
      if (shouldHave) nextTags.add(shelfName);
      await notifier.setBookShelves(b.bookId, nextTags);
    }
  }
}
