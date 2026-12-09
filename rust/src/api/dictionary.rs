use anyhow::{Context, Result};
use flutter_rust_bridge::frb;
use rusqlite::{params, Connection, OpenFlags};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

static DICT_CONN: OnceLock<Mutex<Connection>> = OnceLock::new();

#[derive(Debug, Clone)]
pub struct DictSense {
    pub part_of_speech: String,
    pub definition: String,
    pub example: Option<String>,
    pub synonyms: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct DictionaryEntry {
    pub headword: String,
    pub queried_word: String,
    pub ipa: Option<String>,
    pub etymology: Option<String>,
    pub senses: Vec<DictSense>,
}

#[frb]
pub fn write_zstd_asset_to_file(compressed_bytes: Vec<u8>, out_path: String) -> Result<()> {
    let decoded = zstd::decode_all(compressed_bytes.as_slice())
        .context("Failed zstd-decompressing bundled dictionary asset")?;
    let out = Path::new(&out_path);
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = out.with_extension("tmp");
    std::fs::write(&tmp, &decoded)?;
    std::fs::rename(&tmp, out)?;
    Ok(())
}

#[frb]
pub fn init_offline_dictionary(dict_db_path: String) -> Result<()> {
    if DICT_CONN.get().is_some() {
        return Ok(());
    }
    let conn = Connection::open_with_flags(
        Path::new(&dict_db_path),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .context("Failed to open bundled offline dictionary DB")?;
    conn.execute_batch("PRAGMA query_only = ON; PRAGMA mmap_size = 33554432;")?;
    let _ = DICT_CONN.set(Mutex::new(conn));
    Ok(())
}

#[frb]
pub fn lookup_offline_word(raw_word: String) -> Result<Option<DictionaryEntry>> {
    let cleaned = normalize_lookup_word(&raw_word);
    if cleaned.is_empty() {
        return Ok(None);
    }

    let Some(dict_mutex) = DICT_CONN.get() else {
        return Ok(None);
    };
    let conn = dict_mutex.lock().unwrap();

    let lemma_id = lookup_lemma_with_variants(&conn, &cleaned).or_else(|| {
        if cleaned.contains('-') {
            cleaned
                .split('-')
                .map(str::trim)
                .filter(|part| part.len() >= 2)
                .find_map(|part| lookup_lemma_with_variants(&conn, part))
        } else {
            None
        }
    });

    let Some(id) = lemma_id else {
        return Ok(None);
    };

    let (headword, ipa, etymology): (String, Option<String>, Option<String>) = conn.query_row(
        "SELECT word, ipa, etymology FROM lemmas WHERE lemma_id = ?1",
        params![id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;

    let mut stmt = conn.prepare_cached(
        "SELECT pos, definition, example, synonyms FROM senses WHERE lemma_id = ?1 ORDER BY sense_id ASC LIMIT 12",
    )?;
    let senses = stmt
        .query_map(params![id], |r| {
            let syn_raw: Option<String> = r.get(3)?;
            let synonyms = syn_raw
                .unwrap_or_default()
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .take(6)
                .collect();
            Ok(DictSense {
                part_of_speech: r.get(0)?,
                definition: r.get(1)?,
                example: r.get(2)?,
                synonyms,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    Ok(Some(DictionaryEntry {
        headword,
        queried_word: cleaned,
        ipa,
        etymology,
        senses,
    }))
}

fn normalize_lookup_word(raw_word: &str) -> String {
    let mut out = String::with_capacity(raw_word.len());
    for ch in raw_word.trim().chars() {
        match ch {
            '\u{00AD}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' => {}
            '\u{2018}' | '\u{2019}' | '\u{02BC}' => out.push('\''),
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' => out.push('-'),
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
            _ => out.push(ch),
        }
    }
    out.trim_matches(|c: char| !c.is_alphabetic() && c != '-' && c != '\'')
        .to_lowercase()
}

fn lookup_lemma_with_variants(conn: &Connection, cleaned: &str) -> Option<i64> {
    find_lemma_id(conn, cleaned)
        .or_else(|| find_inflection_lemma(conn, cleaned))
        .or_else(|| {
            candidate_english_stems(cleaned)
                .into_iter()
                .find_map(|stem| find_lemma_id(conn, &stem).or_else(|| find_inflection_lemma(conn, &stem)))
        })
}

fn find_lemma_id(conn: &Connection, word: &str) -> Option<i64> {
    conn.query_row(
        "SELECT lemma_id FROM lemmas WHERE word = ?1 LIMIT 1",
        params![word],
        |r| r.get(0),
    )
    .ok()
}

fn find_inflection_lemma(conn: &Connection, form: &str) -> Option<i64> {
    conn.query_row(
        "SELECT lemma_id FROM inflections WHERE form = ?1 LIMIT 1",
        params![form],
        |r| r.get(0),
    )
    .ok()
}

fn candidate_english_stems(word: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(s) = word.strip_suffix("'s").or_else(|| word.strip_suffix("’s")) {
        out.push(s.into());
    }
    if let Some(s) = word.strip_suffix("ies") {
        out.push(format!("{s}y"));
    }
    if let Some(s) = word.strip_suffix("ied") {
        out.push(format!("{s}y"));
    }
    if let Some(s) = word.strip_suffix("ing") {
        out.push(s.into());
        out.push(format!("{s}e"));
        if s.len() >= 3 && s.as_bytes()[s.len() - 1] == s.as_bytes()[s.len() - 2] {
            out.push(s[..s.len() - 1].into());
        }
    }
    if let Some(s) = word.strip_suffix("ed") {
        out.push(s.into());
        out.push(format!("{s}e"));
    }
    if let Some(s) = word.strip_suffix("ally") {
        out.push(format!("{s}al"));
        out.push(s.into());
    }
    if let Some(s) = word.strip_suffix("ly") {
        out.push(s.into());
    }
    if let Some(s) = word.strip_suffix("ness") {
        out.push(s.into());
    }
    if let Some(s) = word.strip_suffix("es") {
        out.push(s.into());
    }
    if let Some(s) = word.strip_suffix('s') {
        out.push(s.into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn initializes_and_looks_up_direct_inflection_and_stem_words() -> Result<()> {
        let db_path = std::env::temp_dir().join(format!("vellum_dict_ffi_{}.db", std::process::id()));
        if db_path.exists() {
            fs::remove_file(&db_path)?;
        }

        {
            let conn = Connection::open(&db_path)?;
            conn.execute_batch(
                "CREATE TABLE lemmas (
                     lemma_id INTEGER PRIMARY KEY,
                     word TEXT NOT NULL COLLATE NOCASE,
                     ipa TEXT,
                     etymology TEXT
                 );
                 CREATE TABLE inflections (
                     form TEXT PRIMARY KEY COLLATE NOCASE,
                     lemma_id INTEGER NOT NULL
                 ) WITHOUT ROWID;
                 CREATE TABLE senses (
                     sense_id INTEGER PRIMARY KEY,
                     lemma_id INTEGER NOT NULL,
                     pos TEXT NOT NULL,
                     definition TEXT NOT NULL,
                     example TEXT,
                     synonyms TEXT
                 );",
            )?;
            conn.execute(
                "INSERT INTO lemmas VALUES (1, 'study', '/ˈstʌdi/', 'From Latin studium.')",
                [],
            )?;
            conn.execute(
                "INSERT INTO lemmas VALUES (2, 'run', '/ɹʌn/', NULL)",
                [],
            )?;
            conn.execute("INSERT INTO inflections VALUES ('studied', 1)", [])?;
            conn.execute(
                "INSERT INTO senses VALUES (1, 1, 'verb', 'To acquire knowledge.', 'She studied late.', 'examine, read')",
                [],
            )?;
            conn.execute(
                "INSERT INTO senses VALUES (2, 2, 'verb', 'To move swiftly on foot.', NULL, 'sprint')",
                [],
            )?;
        }

        init_offline_dictionary(db_path.to_string_lossy().into_owned())?;

        // Direct lemma + punctuation stripping
        let direct = lookup_offline_word("  \"Study,\" ".into())?.expect("study entry");
        assert_eq!(direct.headword, "study");
        assert_eq!(direct.ipa.as_deref(), Some("/ˈstʌdi/"));
        assert_eq!(direct.senses[0].synonyms, vec!["examine", "read"]);

        // Inflection table lookup: studied -> study
        let infl = lookup_offline_word("Studied".into())?.expect("studied inflection");
        assert_eq!(infl.headword, "study");
        assert_eq!(infl.queried_word, "studied");

        // Stemming fallback with doubled consonant: running -> run
        let stemmed = lookup_offline_word("running".into())?.expect("running stem");
        assert_eq!(stemmed.headword, "run");

        // Missing word returns None
        assert!(lookup_offline_word("nonexistentword".into())?.is_none());

        fs::remove_file(&db_path)?;
        Ok(())
    }
}
