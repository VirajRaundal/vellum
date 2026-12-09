import 'dart:io';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/rust/api/dictionary.dart' as rust_dict;

typedef DictionaryLookupFn = Future<rust_dict.DictionaryEntry?> Function(
  String word,
);

const MethodChannel _iosDictChannel = MethodChannel('com.vellum.reader/ios_dict');

Future<void> showOfflineDictionarySheet({
  required BuildContext context,
  required String word,
  required VellumThemePalette palette,
  DictionaryLookupFn? lookupOverride,
}) async {
  if (Platform.isIOS && lookupOverride == null) {
    try {
      final hasDef = await _iosDictChannel.invokeMethod<bool>(
            'hasDefinition',
            <String, dynamic>{'term': word.trim()},
          ) ??
          false;
      if (hasDef) {
        final opened = await _iosDictChannel.invokeMethod<bool>(
              'openSystemDictionary',
              <String, dynamic>{'term': word.trim()},
            ) ??
            false;
        if (opened) return;
      }
    } catch (_) {
      // Fall back to bottom sheet UI if platform channel is unavailable.
    }
  }
  if (!context.mounted) return;
  return showModalBottomSheet<void>(
    context: context,
    backgroundColor: palette.hudSurface,
    isScrollControlled: true,
    shape: const RoundedRectangleBorder(
      borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
    ),
    builder: (ctx) => OfflineDictionarySheet(
      initialWord: word,
      palette: palette,
      lookupOverride: lookupOverride,
    ),
  );
}

class _LookupStackItem {
  final String word;
  final Future<rust_dict.DictionaryEntry?> future;

  const _LookupStackItem({required this.word, required this.future});
}

class OfflineDictionarySheet extends StatefulWidget {
  final String initialWord;
  final VellumThemePalette palette;
  final DictionaryLookupFn? lookupOverride;

  const OfflineDictionarySheet({
    super.key,
    required this.initialWord,
    required this.palette,
    this.lookupOverride,
  });

  @override
  State<OfflineDictionarySheet> createState() => _OfflineDictionarySheetState();
}

class _OfflineDictionarySheetState extends State<OfflineDictionarySheet> {
  final List<_LookupStackItem> _stack = [];

  @override
  void initState() {
    super.initState();
    _pushWord(widget.initialWord);
  }

  void _pushWord(String rawWord) {
    final trimmed = rawWord.trim();
    if (trimmed.isEmpty) return;
    final fn = widget.lookupOverride ??
        (String w) => rust_dict.lookupOfflineWord(rawWord: w);
    setState(() {
      _stack.add(_LookupStackItem(word: trimmed, future: fn(trimmed)));
    });
  }

  void _popWord() {
    if (_stack.length <= 1) return;
    setState(() {
      _stack.removeLast();
    });
  }

  @override
  Widget build(BuildContext context) {
    final palette = widget.palette;
    final current = _stack.last;

    return SafeArea(
      top: false,
      child: ConstrainedBox(
        constraints: BoxConstraints(
          maxHeight: MediaQuery.sizeOf(context).height * 0.68,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            const SizedBox(height: 10),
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
            if (_stack.length > 1)
              Padding(
                padding: const EdgeInsets.fromLTRB(12, 6, 12, 0),
                child: Align(
                  alignment: Alignment.centerLeft,
                  child: TextButton.icon(
                    key: const ValueKey('dict_back_btn'),
                    onPressed: _popWord,
                    icon: Icon(
                      Icons.arrow_back_rounded,
                      size: 18,
                      color: palette.accent,
                    ),
                    label: Text(
                      'Back to ${_stack[_stack.length - 2].word}',
                      style: TextStyle(
                        color: palette.accent,
                        fontSize: 13,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                ),
              ),
            Flexible(
              child: FutureBuilder<rust_dict.DictionaryEntry?>(
                future: current.future,
                builder: (context, snapshot) {
                  if (snapshot.connectionState == ConnectionState.waiting) {
                    return Padding(
                      padding: const EdgeInsets.all(32),
                      child: Center(
                        child: CircularProgressIndicator(color: palette.accent),
                      ),
                    );
                  }

                  final entry = snapshot.data;
                  if (entry == null) {
                    return Padding(
                      padding: const EdgeInsets.fromLTRB(20, 20, 20, 28),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            current.word,
                            style: TextStyle(
                              color: palette.foreground,
                              fontSize: 22,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                          const SizedBox(height: 8),
                          Text(
                            'No offline dictionary entry found for "${current.word}".',
                            style: TextStyle(
                              color: palette.mutedForeground,
                              fontSize: 14,
                            ),
                          ),
                          if (Platform.isIOS && widget.lookupOverride == null) ...[
                            const SizedBox(height: 12),
                            FilledButton.tonalIcon(
                              onPressed: () {
                                _iosDictChannel.invokeMethod<bool>(
                                  'openSystemDictionary',
                                  <String, dynamic>{'term': current.word},
                                );
                              },
                              icon: const Icon(Icons.menu_book_outlined, size: 18),
                              label: const Text('Look Up in Apple Dictionary'),
                            ),
                          ],
                        ],
                      ),
                    );
                  }

                  final grouped = <String, List<rust_dict.DictSense>>{};
                  for (final s in entry.senses) {
                    grouped
                        .putIfAbsent(s.partOfSpeech, () => [])
                        .add(s);
                  }

                  return SingleChildScrollView(
                    padding: const EdgeInsets.fromLTRB(20, 12, 20, 24),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          crossAxisAlignment: CrossAxisAlignment.baseline,
                          textBaseline: TextBaseline.alphabetic,
                          children: [
                            Expanded(
                              child: Text(
                                entry.headword,
                                style: TextStyle(
                                  color: palette.foreground,
                                  fontSize: 24,
                                  fontWeight: FontWeight.w700,
                                ),
                              ),
                            ),
                            if (entry.ipa != null && entry.ipa!.isNotEmpty)
                              Container(
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 10,
                                  vertical: 4,
                                ),
                                decoration: BoxDecoration(
                                  color: palette.footnotePill,
                                  borderRadius: BorderRadius.circular(12),
                                ),
                                child: Text(
                                  entry.ipa!,
                                  style: TextStyle(
                                    color: palette.mutedForeground,
                                    fontSize: 13,
                                    fontFamily: 'Inter',
                                  ),
                                ),
                              ),
                          ],
                        ),
                        const SizedBox(height: 14),
                        for (final posGroup in grouped.entries) ...[
                          Container(
                            margin: const EdgeInsets.only(bottom: 8),
                            padding: const EdgeInsets.symmetric(
                              horizontal: 8,
                              vertical: 3,
                            ),
                            decoration: BoxDecoration(
                              color: palette.accent.withValues(alpha: 0.14),
                              borderRadius: BorderRadius.circular(6),
                            ),
                            child: Text(
                              posGroup.key,
                              style: TextStyle(
                                color: palette.accent,
                                fontSize: 11.5,
                                fontWeight: FontWeight.w700,
                                letterSpacing: 0.4,
                              ),
                            ),
                          ),
                          for (var i = 0; i < posGroup.value.length; i++) ...[
                            _SenseTile(
                              index: i + 1,
                              sense: posGroup.value[i],
                              palette: palette,
                              onTapSynonym: _pushWord,
                            ),
                          ],
                          const SizedBox(height: 8),
                        ],
                        if (entry.etymology != null &&
                            entry.etymology!.trim().isNotEmpty) ...[
                          Divider(
                            color:
                                palette.mutedForeground.withValues(alpha: 0.2),
                          ),
                          const SizedBox(height: 8),
                          Text(
                            'ORIGIN',
                            style: TextStyle(
                              color: palette.mutedForeground,
                              fontSize: 11,
                              fontWeight: FontWeight.w700,
                              letterSpacing: 0.8,
                            ),
                          ),
                          const SizedBox(height: 4),
                          Text(
                            entry.etymology!,
                            style: TextStyle(
                              color: palette.mutedForeground,
                              fontSize: 13,
                              height: 1.45,
                            ),
                          ),
                        ],
                      ],
                    ),
                  );
                },
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _SenseTile extends StatelessWidget {
  final int index;
  final rust_dict.DictSense sense;
  final VellumThemePalette palette;
  final ValueChanged<String> onTapSynonym;

  const _SenseTile({
    required this.index,
    required this.sense,
    required this.palette,
    required this.onTapSynonym,
  });

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(bottom: 10),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                '$index. ',
                style: TextStyle(
                  color: palette.mutedForeground,
                  fontSize: 14,
                  fontWeight: FontWeight.w600,
                ),
              ),
              Expanded(
                child: Text(
                  sense.definition,
                  style: TextStyle(
                    color: palette.foreground,
                    fontSize: 14.5,
                    height: 1.45,
                  ),
                ),
              ),
            ],
          ),
          if (sense.example != null && sense.example!.trim().isNotEmpty) ...[
            const SizedBox(height: 4),
            Padding(
              padding: const EdgeInsets.only(left: 18),
              child: Text(
                '“${sense.example!}”',
                style: TextStyle(
                  color: palette.mutedForeground,
                  fontSize: 13,
                  fontStyle: FontStyle.italic,
                ),
              ),
            ),
          ],
          if (sense.synonyms.isNotEmpty) ...[
            const SizedBox(height: 6),
            Padding(
              padding: const EdgeInsets.only(left: 18),
              child: Wrap(
                spacing: 6,
                runSpacing: 6,
                children: [
                  for (final syn in sense.synonyms)
                    ActionChip(
                      label: Text(
                        syn,
                        style: TextStyle(
                          color: palette.accent,
                          fontSize: 12,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                      backgroundColor: palette.footnotePill,
                      side: BorderSide.none,
                      visualDensity: VisualDensity.compact,
                      onPressed: () => onTapSynonym(syn),
                    ),
                ],
              ),
            ),
          ],
        ],
      ),
    );
  }
}
