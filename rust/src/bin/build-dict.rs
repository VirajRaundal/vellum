use anyhow::{Context, Result};
use clap::Parser;
use flate2::read::MultiGzDecoder;
use rusqlite::{params, Connection};
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Compiles a Kaikki.org English Wiktionary JSONL (.jsonl or .jsonl.gz) dump
/// into Vellum's read-only `vellum_en_dict.db` and optional `en_dehyphen.fst.zst`.
#[derive(Parser, Debug)]
#[command(name = "build-dict", version, about)]
struct Cli {
    /// Path to kaikki.org-dictionary-English.jsonl (or .jsonl.gz)
    input_jsonl: Option<PathBuf>,

    /// Rebuild only the de-hyphenation FST from an existing SQLite dictionary + optional wordlist
    #[arg(long)]
    fst_from_db: Option<PathBuf>,

    /// Output path for read-only SQLite dictionary asset
    #[arg(short, long, default_value = "../assets/dictionaries/vellum_en_dict.db")]
    out_db: PathBuf,

    /// Optional output path for Stage 3 de-hyphenation FST (zstd-compressed)
    #[arg(long)]
    out_fst: Option<PathBuf>,

    /// Maximum senses retained per part-of-speech per word
    #[arg(long, default_value_t = 4)]
    max_senses_per_pos: usize,

    /// Maximum total senses retained per lemma
    #[arg(long, default_value_t = 10)]
    max_senses_per_lemma: usize,

    /// Keep obsolete / archaic-only senses (excluded by default to save ~35% DB size)
    #[arg(long, default_value_t = false)]
    include_archaic: bool,

    /// Produce a lean mobile DB (~2.5 MB): top 35,000 common lemmas, max 2 senses/POS, no examples/etymology
    #[arg(long, default_value_t = false)]
    compact: bool,

    /// Maximum lemmas retained when --compact is enabled
    #[arg(long, default_value_t = 35_000)]
    compact_limit: usize,
}

#[derive(Deserialize)]
struct KaikkiEntry {
    word: Option<String>,
    lang_code: Option<String>,
    pos: Option<String>,
    #[serde(default)]
    sounds: Vec<KaikkiSound>,
    etymology_text: Option<String>,
    #[serde(default)]
    forms: Vec<KaikkiForm>,
    #[serde(default)]
    senses: Vec<KaikkiSense>,
    #[serde(default)]
    synonyms: Vec<KaikkiWordRef>,
}

#[derive(Deserialize)]
struct KaikkiSound {
    ipa: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Deserialize)]
struct KaikkiForm {
    form: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Deserialize)]
struct KaikkiSense {
    #[serde(default)]
    glosses: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    examples: Vec<KaikkiExample>,
    #[serde(default)]
    synonyms: Vec<KaikkiWordRef>,
    #[serde(default)]
    form_of: Vec<KaikkiWordRef>,
    #[serde(default)]
    alt_of: Vec<KaikkiWordRef>,
}

#[derive(Deserialize)]
struct KaikkiExample {
    text: Option<String>,
}

#[derive(Deserialize)]
struct KaikkiWordRef {
    word: Option<String>,
}

const ALLOWED_POS: &[&str] = &[
    "noun", "verb", "adj", "adv", "prep", "conj", "pron", "det", "intj", "num", "article",
];

const IGNORED_FORM_TAGS: &[&str] = &[
    "table-tags",
    "inflection-template",
    "class",
    "romanization",
    "canonical",
    "error-unknown-tag",
];

const ARCHAIC_TAGS: &[&str] = &["obsolete", "archaic", "historical", "dated"];

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Some(db_path) = &cli.fst_from_db {
        let fst_out = cli
            .out_fst
            .as_deref()
            .context("--out-fst is required with --fst-from-db")?;
        return build_fst_from_sqlite(db_path, fst_out);
    }
    build_dictionary(&cli)
}

fn build_fst_from_sqlite(db_path: &Path, out_fst: &Path) -> Result<()> {
    let conn = Connection::open(db_path)?;
    let mut words = BTreeSet::new();
    for sql in ["SELECT word FROM lemmas", "SELECT form FROM inflections"] {
        let mut stmt = conn.prepare(sql)?;
        for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
            let w = row?.trim().to_lowercase();
            if is_valid_fst_word(&w) {
                words.insert(w);
            }
        }
    }
    if let Ok(sys_words) = fs::read_to_string("/usr/share/dict/words") {
        for line in sys_words.lines() {
            let w = line.trim();
            if is_valid_fst_word(w) {
                words.insert(w.to_string());
            }
        }
    }
    write_compressed_fst(out_fst, &words)?;
    println!("Built FST with {} words -> {}", words.len(), out_fst.display());
    Ok(())
}

fn build_dictionary(cli: &Cli) -> Result<()> {
    let input_jsonl = cli
        .input_jsonl
        .as_deref()
        .context("input_jsonl is required unless --fst-from-db is passed")?;
    let start = Instant::now();

    if let Some(parent) = cli.out_db.parent() {
        fs::create_dir_all(parent)?;
    }
    if cli.out_db.exists() {
        fs::remove_file(&cli.out_db)?;
    }

    let mut conn = Connection::open(&cli.out_db)
        .with_context(|| format!("Failed creating {}", cli.out_db.display()))?;

    conn.execute_batch(
        "PRAGMA page_size = 4096;
         PRAGMA journal_mode = OFF;
         PRAGMA synchronous = OFF;
         PRAGMA locking_mode = EXCLUSIVE;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -65536;",
    )?;

    conn.execute_batch(
        "CREATE TABLE lemmas (
             lemma_id   INTEGER PRIMARY KEY,
             word       TEXT NOT NULL COLLATE NOCASE,
             ipa        TEXT,
             etymology  TEXT
         );
         CREATE TABLE inflections (
             form      TEXT PRIMARY KEY COLLATE NOCASE,
             lemma_id  INTEGER NOT NULL REFERENCES lemmas(lemma_id)
         ) WITHOUT ROWID;
         CREATE TABLE senses (
             sense_id    INTEGER PRIMARY KEY,
             lemma_id    INTEGER NOT NULL REFERENCES lemmas(lemma_id),
             pos         TEXT NOT NULL,
             definition  TEXT NOT NULL,
             example     TEXT,
             synonyms    TEXT
         );",
    )?;

    let reader = open_streaming_reader(input_jsonl)?;

    let mut lemma_ids: HashMap<String, i64> = HashMap::with_capacity(200_000);
    let mut lemma_sense_counts: HashMap<i64, usize> = HashMap::with_capacity(200_000);
    let mut lemma_has_ipa: HashSet<i64> = HashSet::with_capacity(150_000);
    let mut lemma_has_etym: HashSet<i64> = HashSet::with_capacity(150_000);
    let mut pending_inflections: Vec<(String, String)> = Vec::with_capacity(400_000);
    let mut fst_words: BTreeSet<String> = BTreeSet::new();

    let mut next_lemma_id: i64 = 1;
    let mut lines_read: u64 = 0;
    let mut senses_inserted: u64 = 0;

    println!("Streaming Kaikki dump: {}", input_jsonl.display());

    {
        let tx = conn.transaction()?;
        let mut ins_lemma = tx.prepare(
            "INSERT INTO lemmas (lemma_id, word, ipa, etymology) VALUES (?1, ?2, ?3, ?4)",
        )?;
        let mut upd_ipa = tx.prepare("UPDATE lemmas SET ipa = ?1 WHERE lemma_id = ?2")?;
        let mut upd_etym = tx.prepare("UPDATE lemmas SET etymology = ?1 WHERE lemma_id = ?2")?;
        let mut ins_sense = tx.prepare(
            "INSERT INTO senses (lemma_id, pos, definition, example, synonyms)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;

        let mut line_buf = String::with_capacity(8192);
        let mut buf_reader = BufReader::with_capacity(256 * 1024, reader);

        loop {
            line_buf.clear();
            let bytes = buf_reader.read_line(&mut line_buf)?;
            if bytes == 0 {
                break;
            }
            lines_read += 1;
            if lines_read % 200_000 == 0 {
                println!(
                    "  ... scanned {:>7} lines | {} lemmas | {} senses ({:.1}s)",
                    lines_read,
                    lemma_ids.len(),
                    senses_inserted,
                    start.elapsed().as_secs_f32()
                );
            }

            let Ok(entry) = serde_json::from_str::<KaikkiEntry>(&line_buf) else {
                continue;
            };
            if entry.lang_code.as_deref() != Some("en") {
                continue;
            }
            let Some(raw_word) = entry.word.as_deref() else {
                continue;
            };
            let word = raw_word.trim();
            if !is_valid_lexical_headword(word) {
                continue;
            }
            let Some(pos) = entry.pos.as_deref() else {
                continue;
            };
            if !ALLOWED_POS.contains(&pos) {
                continue;
            }

            let word_lc = word.to_lowercase();
            if cli.out_fst.is_some() && is_valid_fst_word(&word_lc) {
                fst_words.insert(word_lc.clone());
            }

            let mut real_senses = Vec::new();
            let mut form_targets = Vec::new();

            for s in &entry.senses {
                let is_form_stub = !s.form_of.is_empty()
                    || !s.alt_of.is_empty()
                    || s.tags.iter().any(|t| t == "form-of" || t == "alt-of");

                if is_form_stub {
                    for target in s.form_of.iter().chain(s.alt_of.iter()) {
                        if let Some(tw) = target.word.as_deref() {
                            let tw_clean = tw.trim().to_lowercase();
                            if is_valid_lexical_headword(&tw_clean) && tw_clean != word_lc {
                                form_targets.push(tw_clean);
                            }
                        }
                    }
                    continue;
                }

                if !cli.include_archaic
                    && s.tags.iter().any(|t| ARCHAIC_TAGS.contains(&t.as_str()))
                {
                    continue;
                }

                let Some(def) = s.glosses.last().map(|g| g.trim()).filter(|g| !g.is_empty()) else {
                    continue;
                };
                if def.len() < 4 || def.len() > 360 {
                    continue;
                }

                real_senses.push((s, def));
            }

            for target_lc in form_targets {
                pending_inflections.push((word_lc.clone(), target_lc));
            }

            if real_senses.is_empty() {
                continue;
            }

            let ipa = select_best_ipa(&entry.sounds);
            let etym = if cli.compact {
                None
            } else {
                entry
                    .etymology_text
                    .as_deref()
                    .and_then(|e| sanitize_etymology(e, 320))
            };

            let lemma_id = if let Some(&existing_id) = lemma_ids.get(&word_lc) {
                if let Some(ref ipa_val) = ipa {
                    if lemma_has_ipa.insert(existing_id) {
                        upd_ipa.execute(params![ipa_val, existing_id])?;
                    }
                }
                if let Some(ref etym_val) = etym {
                    if lemma_has_etym.insert(existing_id) {
                        upd_etym.execute(params![etym_val, existing_id])?;
                    }
                }
                existing_id
            } else {
                let id = next_lemma_id;
                next_lemma_id += 1;
                ins_lemma.execute(params![id, word, ipa, etym])?;
                lemma_ids.insert(word_lc.clone(), id);
                if ipa.is_some() {
                    lemma_has_ipa.insert(id);
                }
                if etym.is_some() {
                    lemma_has_etym.insert(id);
                }
                id
            };

            for f in &entry.forms {
                if f.tags
                    .iter()
                    .any(|t| IGNORED_FORM_TAGS.contains(&t.as_str()))
                {
                    continue;
                }
                if let Some(raw_form) = f.form.as_deref() {
                    let form_lc = raw_form.trim().to_lowercase();
                    if is_valid_lexical_headword(&form_lc) && form_lc != word_lc {
                        pending_inflections.push((form_lc.clone(), word_lc.clone()));
                        if cli.out_fst.is_some() && is_valid_fst_word(&form_lc) {
                            fst_words.insert(form_lc);
                        }
                    }
                }
            }

            let entry_syns: Vec<&str> = entry
                .synonyms
                .iter()
                .filter_map(|w| w.word.as_deref())
                .map(str::trim)
                .filter(|w| !w.is_empty() && w.len() <= 32)
                .take(6)
                .collect();

            let total_so_far = lemma_sense_counts.entry(lemma_id).or_insert(0);
            let mut added_for_pos = 0usize;
            let mut seen_defs: HashSet<&str> = HashSet::new();

            let max_per_pos = if cli.compact {
                cli.max_senses_per_pos.min(2)
            } else {
                cli.max_senses_per_pos
            };
            for (s, def) in real_senses {
                if *total_so_far >= cli.max_senses_per_lemma
                    || added_for_pos >= max_per_pos
                {
                    break;
                }
                if !seen_defs.insert(def) {
                    continue;
                }

                let example = if cli.compact {
                    None
                } else {
                    s.examples
                        .iter()
                        .filter_map(|ex| ex.text.as_deref())
                        .map(str::trim)
                        .find(|t| t.len() >= 10 && t.len() <= 180)
                        .map(|t| t.replace('\n', " "))
                };

                let syn_csv = build_synonym_csv(&s.synonyms, &entry_syns, added_for_pos == 0);

                ins_sense.execute(params![lemma_id, pos, def, example, syn_csv])?;
                *total_so_far += 1;
                added_for_pos += 1;
                senses_inserted += 1;
            }
        }

        let mut ins_infl = tx.prepare(
            "INSERT OR IGNORE INTO inflections (form, lemma_id) VALUES (?1, ?2)",
        )?;
        let mut inflections_inserted: u64 = 0;

        for (form_lc, target_lemma_lc) in pending_inflections {
            if lemma_ids.contains_key(&form_lc) {
                continue;
            }
            if let Some(&target_id) = lemma_ids.get(&target_lemma_lc) {
                ins_infl.execute(params![form_lc, target_id])?;
                inflections_inserted += 1;
            }
        }

        drop(ins_lemma);
        drop(upd_ipa);
        drop(upd_etym);
        drop(ins_sense);
        drop(ins_infl);

        tx.commit()?;
        println!(
            "Inserted {} lemmas, {} senses, {} inflections.",
            lemma_ids.len(),
            senses_inserted,
            inflections_inserted
        );
    }

    if cli.compact && lemma_ids.len() > cli.compact_limit {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "CREATE TEMP TABLE keep_lemmas AS
             SELECT l.lemma_id
             FROM lemmas l
             JOIN (
                 SELECT lemma_id, COUNT(*) AS cnt
                 FROM senses
                 GROUP BY lemma_id
             ) s ON s.lemma_id = l.lemma_id
             ORDER BY
                 (CASE WHEN l.ipa IS NOT NULL THEN 8 ELSE 0 END)
                 + MIN(s.cnt, 6)
                 + (CASE WHEN length(l.word) <= 10 AND l.word GLOB '[a-z]*' THEN 5 ELSE 0 END) DESC,
                 length(l.word) ASC;",
        )?;
        tx.execute(
            "DELETE FROM keep_lemmas WHERE rowid > ?1;",
            params![cli.compact_limit as i64],
        )?;
        tx.execute_batch(
            "DELETE FROM senses WHERE lemma_id NOT IN (SELECT lemma_id FROM keep_lemmas);
             DELETE FROM inflections WHERE lemma_id NOT IN (SELECT lemma_id FROM keep_lemmas);
             DELETE FROM lemmas WHERE lemma_id NOT IN (SELECT lemma_id FROM keep_lemmas);
             DROP TABLE keep_lemmas;",
        )?;
        tx.commit()?;
    }

    conn.execute_batch(
        "CREATE INDEX idx_lemmas_word ON lemmas(word);
         CREATE INDEX idx_senses_lemma ON senses(lemma_id);
         ANALYZE;
         PRAGMA journal_mode = DELETE;
         VACUUM;",
    )?;
    drop(conn);

    if let Some(fst_path) = &cli.out_fst {
        write_compressed_fst(fst_path, &fst_words)?;
    }

    Ok(())
}

fn open_streaming_reader(path: &Path) -> Result<Box<dyn Read>> {
    let file = File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
    let is_gzip = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("gz"));
    if is_gzip {
        Ok(Box::new(MultiGzDecoder::new(file)))
    } else {
        Ok(Box::new(file))
    }
}

fn is_valid_lexical_headword(w: &str) -> bool {
    if w.len() < 2 || w.len() > 36 || w.chars().any(char::is_whitespace) {
        return false;
    }
    let mut has_alpha = false;
    for ch in w.chars() {
        if ch.is_alphabetic() {
            has_alpha = true;
        } else if !matches!(ch, '-' | '\'' | '’') {
            return false;
        }
    }
    has_alpha && !w.starts_with('-') && !w.ends_with('-')
}

fn is_valid_fst_word(w: &str) -> bool {
    w.len() >= 2
        && w.len() <= 28
        && w.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
        && !w.starts_with('-')
        && !w.ends_with('-')
}

fn select_best_ipa(sounds: &[KaikkiSound]) -> Option<String> {
    let preferred = sounds.iter().find(|s| {
        s.ipa.is_some()
            && s.tags
                .iter()
                .any(|t| matches!(t.as_str(), "US" | "General-American" | "UK" | "Received-Pronunciation"))
    });
    preferred
        .or_else(|| sounds.iter().find(|s| s.ipa.is_some()))
        .and_then(|s| s.ipa.as_deref())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.len() <= 64)
}

fn sanitize_etymology(raw: &str, max_chars: usize) -> Option<String> {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.len() < 8 {
        return None;
    }
    if collapsed.chars().count() <= max_chars {
        return Some(collapsed);
    }
    let mut clipped: String = collapsed.chars().take(max_chars).collect();
    if let Some(last_space) = clipped.rfind(' ') {
        clipped.truncate(last_space);
    }
    clipped.push('…');
    Some(clipped)
}

fn build_synonym_csv(
    sense_syns: &[KaikkiWordRef],
    entry_syns: &[&str],
    allow_entry_fallback: bool,
) -> Option<String> {
    let mut unique = Vec::with_capacity(6);
    for w in sense_syns
        .iter()
        .filter_map(|r| r.word.as_deref())
        .map(str::trim)
    {
        if !w.is_empty() && w.len() <= 32 && !unique.contains(&w) {
            unique.push(w);
            if unique.len() >= 6 {
                break;
            }
        }
    }
    if unique.is_empty() && allow_entry_fallback {
        for &w in entry_syns {
            if !unique.contains(&w) {
                unique.push(w);
                if unique.len() >= 6 {
                    break;
                }
            }
        }
    }
    if unique.is_empty() {
        None
    } else {
        Some(unique.join(", "))
    }
}

fn write_compressed_fst(out_path: &Path, sorted_words: &BTreeSet<String>) -> Result<()> {
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut builder = fst::SetBuilder::memory();
    for word in sorted_words {
        builder.insert(word.as_bytes())?;
    }
    let raw_fst = builder.into_inner()?;
    let compressed = zstd::encode_all(raw_fst.as_slice(), 19)?;
    let mut file = File::create(out_path)?;
    file.write_all(&compressed)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYNTHETIC_KAIKKI_15_LINES: &str = r#"{"word":"study","lang_code":"en","pos":"verb","sounds":[{"ipa":"/ˈstʌdi/","tags":["US"]}],"etymology_text":"From Old French estudie, from Latin studium.","forms":[{"form":"studied","tags":["past"]},{"form":"studying","tags":["participle"]},{"form":"ignored-tag","tags":["table-tags"]}],"senses":[{"glosses":["To acquire knowledge by reading or research."],"examples":[{"text":"She studied physics late into the night."}],"synonyms":[{"word":"examine"},{"word":"read"}]},{"glosses":["To observe with archaic zeal."],"tags":["archaic"]}],"synonyms":[{"word":"learn"}]}
{"word":"study","lang_code":"en","pos":"noun","sounds":[{"ipa":"/ˈstʌd.i/","tags":["UK"]}],"senses":[{"glosses":["A room devoted to reading and writing."]}]}
{"word":"studied","lang_code":"en","pos":"verb","senses":[{"glosses":["simple past of study"],"tags":["form-of"],"form_of":[{"word":"study"}]}]}
{"word":"ephemeral","lang_code":"en","pos":"adj","sounds":[{"ipa":"/ɪˈfɛm.ə.ɹəl/","tags":["General-American"]}],"etymology_text":"From Greek ephemeros, lasting only a day.","senses":[{"glosses":["Lasting for a very short time."]}],"synonyms":[{"word":"transient"},{"word":"fleeting"}]}
{"word":"quixotic","lang_code":"en","pos":"adj","sounds":[{"ipa":"/kwɪkˈsɒt.ɪk/","tags":["Received-Pronunciation"]}],"senses":[{"glosses":["Exceedingly idealistic and unrealistic."],"examples":[{"text":"A quixotic quest to build an offline reader."}]}]}
{"word":"run","lang_code":"en","pos":"verb","forms":[{"form":"ran","tags":["past"]}],"senses":[{"glosses":["To move swiftly on foot."]}]}
{"word":"book","lang_code":"en","pos":"noun","forms":[{"form":"books","tags":["plural"]}],"senses":[{"glosses":["A bound collection of printed pages."]}]}
{"word":"light","lang_code":"en","pos":"noun","sounds":[{"ipa":"/laɪt_generic/"},{"ipa":"/laɪt/","tags":["US"]}],"senses":[{"glosses":["Visible electromagnetic radiation."]}]}
{"word":"swiftly","lang_code":"en","pos":"adv","senses":[{"glosses":["In a fast or rapid manner."],"synonyms":[{"word":"quickly"}]}]}
{"word":"ye","lang_code":"en","pos":"pron","senses":[{"glosses":["Plural second-person pronoun."],"tags":["archaic"]}]}
{"word":"étude","lang_code":"fr","pos":"noun","senses":[{"glosses":["A short musical composition."]}]}
{"word":"two words","lang_code":"en","pos":"noun","senses":[{"glosses":["Should be excluded because of whitespace."]}]}
{"word":"a","lang_code":"en","pos":"article","senses":[{"glosses":["Excluded because length < 2."]}]}
{"word":"café","lang_code":"en","pos":"noun","senses":[{"glosses":["A small coffeehouse or restaurant."]}]}
{not valid json line}
"#;

    #[test]
    fn builds_sqlite_and_fst_from_synthetic_kaikki() -> Result<()> {
        let test_dir = std::env::temp_dir().join(format!("vellum_dict_test_{}", std::process::id()));
        if test_dir.exists() {
            fs::remove_dir_all(&test_dir)?;
        }
        fs::create_dir_all(&test_dir)?;

        let jsonl_path = test_dir.join("synthetic.jsonl");
        let db_path = test_dir.join("vellum_en_dict.db");
        let fst_path = test_dir.join("en_dehyphen.fst.zst");

        assert_eq!(SYNTHETIC_KAIKKI_15_LINES.lines().count(), 15);
        fs::write(&jsonl_path, SYNTHETIC_KAIKKI_15_LINES)?;

        let cli = Cli {
            input_jsonl: Some(jsonl_path.clone()),
            fst_from_db: None,
            out_db: db_path.clone(),
            out_fst: Some(fst_path.clone()),
            max_senses_per_pos: 4,
            max_senses_per_lemma: 10,
            include_archaic: false,
            compact: false,
            compact_limit: 35_000,
        };
        build_dictionary(&cli)?;

        let conn = Connection::open(&db_path)?;

        // Verify lemma, IPA, and etymology for "study"
        let (study_id, ipa, etym): (i64, Option<String>, Option<String>) = conn.query_row(
            "SELECT lemma_id, ipa, etymology FROM lemmas WHERE word = 'study'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(ipa.as_deref(), Some("/ˈstʌdi/"));
        assert!(etym.as_deref().unwrap_or_default().contains("Old French"));

        // Verify inflection lookup: studied -> study (via both forms and form_of stub)
        let mapped_id: i64 = conn.query_row(
            "SELECT lemma_id FROM inflections WHERE form = 'studied'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(mapped_id, study_id);

        // Verify archaic sense excluded; verb + noun senses kept (total 2)
        let study_senses: Vec<(String, String, Option<String>)> = {
            let mut stmt = conn.prepare(
                "SELECT pos, definition, synonyms FROM senses WHERE lemma_id = ?1 ORDER BY sense_id",
            )?;
            let rows = stmt
                .query_map([study_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        assert_eq!(study_senses.len(), 2);
        assert_eq!(study_senses[0].0, "verb");
        assert_eq!(study_senses[0].2.as_deref(), Some("examine, read"));
        assert_eq!(study_senses[1].0, "noun");

        // Verify entry-level synonym fallback on "ephemeral"
        let ephemeral_syns: Option<String> = conn.query_row(
            "SELECT s.synonyms FROM senses s JOIN lemmas l ON l.lemma_id = s.lemma_id WHERE l.word = 'ephemeral'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(ephemeral_syns.as_deref(), Some("transient, fleeting"));

        // Verify US IPA preference over generic IPA on "light"
        let light_ipa: Option<String> = conn.query_row(
            "SELECT ipa FROM lemmas WHERE word = 'light'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(light_ipa.as_deref(), Some("/laɪt/"));

        // Verify archaic-only, non-English, multi-word, and 1-char entries were excluded
        for excluded in ["ye", "étude", "two words", "a", "ignored-tag"] {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM lemmas WHERE word = ?1",
                [excluded],
                |r| r.get(0),
            )?;
            assert_eq!(count, 0, "expected {excluded} to be excluded");
        }

        // Verify FST compression + lookup
        let compressed = fs::read(&fst_path)?;
        let raw_fst = zstd::decode_all(compressed.as_slice())?;
        let word_set = fst::Set::new(raw_fst)?;
        for expected in ["study", "studied", "studying", "ephemeral", "quixotic", "books", "ran"] {
            assert!(word_set.contains(expected), "FST missing {expected}");
        }
        assert!(!word_set.contains("café"), "FST must exclude non-ASCII words");
        assert!(!word_set.contains("étude"), "FST must exclude non-English entries");
        assert!(!word_set.contains("two words"), "FST must exclude multi-word entries");
        assert!(!word_set.contains("a"), "FST must exclude single-char entries");

        fs::remove_dir_all(&test_dir)?;
        Ok(())
    }
}
