import 'dart:io';
import 'package:flutter/services.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:vellum/src/rust/api/dictionary.dart' as rust_dict;

class UnpackedAssets {
  final String? dictDbPath;
  final String? dehyphenFstPath;
  const UnpackedAssets({this.dictDbPath, this.dehyphenFstPath});
}

class OfflineAssetUnpacker {
  /// Bump whenever bundled dictionary or FST assets are updated.
  static const String _assetVersion = '4';

  static Future<UnpackedAssets> ensureUnpacked() async {
    final supportDir = await getApplicationSupportDirectory();
    final dictDir = Directory(p.join(supportDir.path, 'dictionaries'));
    await dictDir.create(recursive: true);

    final versionFile = File(p.join(dictDir.path, '.assets_version'));
    final needsRefresh = !versionFile.existsSync() ||
        (await versionFile.readAsString()).trim() != _assetVersion;

    final targetDictPath = p.join(dictDir.path, 'vellum_en_dict.db');
    final dictPath = await _unpackCompressedDictIfPresent(
          bundleKey: 'assets/dictionaries/vellum_en_dict.db.zst',
          targetPath: targetDictPath,
          forceOverwrite: needsRefresh,
        ) ??
        await _unpackAssetIfPresent(
          bundleKey: 'assets/dictionaries/vellum_en_dict.db',
          targetPath: targetDictPath,
          forceOverwrite: needsRefresh,
        );

    final fstPath = await _unpackAssetIfPresent(
      bundleKey: 'assets/dictionaries/en_dehyphen.fst.zst',
      targetPath: p.join(dictDir.path, 'en_dehyphen.fst.zst'),
      forceOverwrite: needsRefresh,
    );

    if (needsRefresh) {
      await versionFile.writeAsString(_assetVersion);
    }

    return UnpackedAssets(dictDbPath: dictPath, dehyphenFstPath: fstPath);
  }

  static Future<String?> _unpackCompressedDictIfPresent({
    required String bundleKey,
    required String targetPath,
    required bool forceOverwrite,
  }) async {
    final outFile = File(targetPath);
    if (!forceOverwrite && outFile.existsSync()) {
      return outFile.path;
    }

    try {
      final data = await rootBundle.load(bundleKey);
      final bytes = data.buffer.asUint8List(data.offsetInBytes, data.lengthInBytes);
      await rust_dict.writeZstdAssetToFile(
        compressedBytes: bytes,
        outPath: targetPath,
      );
      return outFile.path;
    } catch (_) {
      return outFile.existsSync() ? outFile.path : null;
    }
  }

  static Future<String?> _unpackAssetIfPresent({
    required String bundleKey,
    required String targetPath,
    required bool forceOverwrite,
  }) async {
    final outFile = File(targetPath);
    if (!forceOverwrite && outFile.existsSync()) {
      return outFile.path;
    }

    try {
      final data = await rootBundle.load(bundleKey);
      final tmpFile = File('$targetPath.tmp');
      await tmpFile.writeAsBytes(
        data.buffer.asUint8List(data.offsetInBytes, data.lengthInBytes),
        flush: true,
      );
      await tmpFile.rename(targetPath);
      return outFile.path;
    } catch (_) {
      // Gracefully allow dev/test builds before dictionary assets are compiled
      return outFile.existsSync() ? outFile.path : null;
    }
  }
}
