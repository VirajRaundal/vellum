import 'dart:io';
import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:path/path.dart' as p;
import 'package:share_plus/share_plus.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/library/state/library_controller.dart';
import 'package:vellum/src/features/library/widgets/global_search_sheet.dart';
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

  @override
  Widget build(BuildContext context) {
    final asyncState = ref.watch(libraryControllerProvider);
    final palette = ref.watch(typographyProvider).palette;

    return Scaffold(
      backgroundColor: palette.background,
      floatingActionButton: FloatingActionButton.extended(
        key: const ValueKey('import_pdf_fab'),
        backgroundColor: palette.accent,
        foregroundColor: Colors.white,
        onPressed: _pickAndImportPdfs,
        icon: const Icon(Icons.add_rounded),
        label: const Text('Import PDF'),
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
          final width = MediaQuery.sizeOf(context).width;
          final crossAxisCount = width >= 960
              ? 4
              : width >= 640
                  ? 3
                  : 2;
          final books = state.filteredBooks;
          final hero = state.continueReadingBook;
          final totalGridCount = state.activeImports.length + books.length;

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

              if (hero != null)
                SliverToBoxAdapter(
                  child: Padding(
                    padding: const EdgeInsets.fromLTRB(16, 6, 16, 12),
                    child: _ContinueReadingHeroCard(
                      book: hero,
                      booksRootDir: state.booksRootDir,
                      palette: palette,
                      onTap: () => _openBook(context, hero.bookId),
                    ),
                  ),
                ),

              if (state.allTags.isNotEmpty)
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
                            label: const Text('All'),
                            selected: state.selectedTag == null,
                            onSelected: (_) => ref
                                .read(libraryControllerProvider.notifier)
                                .setSelectedTag(null),
                          ),
                        ),
                        for (final tag in state.allTags)
                          Padding(
                            padding: const EdgeInsets.only(right: 8),
                            child: FilterChip(
                              label: Text(tag),
                              selected: state.selectedTag == tag,
                              onSelected: (_) => ref
                                  .read(libraryControllerProvider.notifier)
                                  .setSelectedTag(tag),
                            ),
                          ),
                      ],
                    ),
                  ),
                ),

              if (totalGridCount == 0)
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
              else
                SliverPadding(
                  padding: const EdgeInsets.fromLTRB(16, 12, 16, 96),
                  sliver: SliverGrid(
                    gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
                      crossAxisCount: crossAxisCount,
                      mainAxisSpacing: 16,
                      crossAxisSpacing: 14,
                      childAspectRatio: 0.62,
                    ),
                    delegate: SliverChildBuilderDelegate(
                      (context, index) {
                        if (index < state.activeImports.length) {
                          return _ImportingBookCard(
                            job: state.activeImports[index],
                            palette: palette,
                          );
                        }
                        final book =
                            books[index - state.activeImports.length];
                        return _BookGridCard(
                          book: book,
                          booksRootDir: state.booksRootDir,
                          palette: palette,
                          onTap: () => _openBook(context, book.bookId),
                          onLongPress: () =>
                              _showBookActionsSheet(context, book, palette),
                        );
                      },
                      childCount: totalGridCount,
                    ),
                  ),
                ),
            ],
          );
        },
      ),
    );
  }
}

class _ContinueReadingHeroCard extends StatelessWidget {
  final BookCatalogItem book;
  final String booksRootDir;
  final VellumThemePalette palette;
  final VoidCallback onTap;

  const _ContinueReadingHeroCard({
    required this.book,
    required this.booksRootDir,
    required this.palette,
    required this.onTap,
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
        child: Container(
          padding: const EdgeInsets.all(14),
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
                  width: 66,
                  height: 94,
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
              const SizedBox(width: 14),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      'CONTINUE READING',
                      style: TextStyle(
                        color: palette.accent,
                        fontSize: 10.5,
                        fontWeight: FontWeight.w800,
                        letterSpacing: 0.8,
                      ),
                    ),
                    const SizedBox(height: 4),
                    Text(
                      book.title,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        color: palette.foreground,
                        fontSize: 16,
                        fontWeight: FontWeight.w700,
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
                          fontSize: 12.5,
                        ),
                      ),
                    ],
                    const SizedBox(height: 10),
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
