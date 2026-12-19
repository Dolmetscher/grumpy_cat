//! Translation memory engine.
//!
//! Storage design mirrors what we reverse-engineered from `.sdltm`:
//! - `tus`           — TUs with an exact-match hash on source text
//! - `vocab`         — token -> dense u32 id + document frequency
//! - `fuzzy_index`   — per-TU token id lists (pre-tokenized, blob-serialized),
//!                     the Rust analogue of Trados's `fuzzy_data` fi1/fi2/fi4/fi8 buckets
//!
//! Fuzzy search: candidate preselection by shared rare tokens -> rayon-parallel
//! scoring -> penalty model (length ratio, digit mismatch).

use anyhow::{Context, Result};
use cat_core::{tokenize, TranslationUnit};
use rayon::prelude::*;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

pub mod align;

/// Scored match result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Match {
    pub tu_id: i64,
    pub source_text: String,
    pub target_text: String,
    /// 0..=100 similarity as translators expect it in Trados.
    pub score: f32,
    /// Penalties applied (kind, points), Trados-style.
    pub penalties: Vec<(String, f32)>,
    pub usage_counter: u32,
}

/// In-memory fuzzy index loaded from SQLite: arena of token id lists.
/// Dense and cache-friendly — this is where we beat the 32-bit original.
struct FuzzyIndex {
    /// TU db ids, parallel to `ranges`.
    tu_ids: Vec<i64>,
    /// Flattened token ids for all TUs.
    arena: Vec<u32>,
    /// (start, end) ranges into `arena`.
    ranges: Vec<(usize, usize)>,
    /// vocab token id -> document frequency (how many TUs contain it)
    df: Vec<u32>,
    /// token surface -> vocab id
    vocab: HashMap<String, u32>,
}

impl FuzzyIndex {
    /// Token ids for TU at arena index.
    fn ids(&self, i: usize) -> &[u32] {
        let (s, e) = self.ranges[i];
        &self.arena[s..e]
    }

    /// Candidate arena indexes whose token overlap with the query is worth scoring.
    /// Rare tokens are strong discriminators (Trados's fi1 bucket idea).
    fn candidates(&self, query_ids: &[u32], max_candidates: usize) -> Vec<usize> {
        let mut postings: HashMap<u32, Vec<usize>> = HashMap::new();
        for i in 0..self.ranges.len() {
            for id in self.ids(i) {
                postings.entry(*id).or_default().push(i);
            }
        }
        let mut cand: HashMap<usize, f32> = HashMap::new();
        for id in query_ids {
            if let Some(list) = postings.get(id) {
                let w = 1.0 / (1.0 + self.df[*id as usize] as f32).sqrt();
                for &i in list {
                    *cand.entry(i).or_default() += w;
                }
            }
        }
        let mut v: Vec<(usize, f32)> = cand.into_iter().collect();
        v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        v.truncate(max_candidates);
        v.into_iter().map(|(i, _)| i).collect()
    }
}

/// Persistent TM backed by SQLite.
pub struct TranslationMemory {
    conn: Connection,
    index: Option<FuzzyIndex>,
}

/// TU row from the DB.
#[derive(Debug, Clone)]
pub struct StoredTu {
    pub id: i64,
    pub source_text: String,
    pub target_text: String,
    pub usage_counter: u32,
}

impl TranslationMemory {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path)?;
        Self::init(&conn)?;
        Ok(Self { conn, index: None })
    }

    pub fn open_readonly(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        Self::init(&conn)?;
        Ok(Self { conn, index: None })
    }

    pub fn in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(&conn)?;
        Ok(Self { conn, index: None })
    }

    fn init(conn: &Connection) -> Result<()> {
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;

            CREATE TABLE IF NOT EXISTS meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS tus (
                id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL,
                source_text TEXT NOT NULL,
                target_text TEXT NOT NULL,
                source_hash INTEGER NOT NULL,
                creation_user TEXT NOT NULL DEFAULT '',
                change_user TEXT NOT NULL DEFAULT '',
                usage_counter INTEGER NOT NULL DEFAULT 0,
                status TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_tus_hash ON tus (source_hash);
            CREATE TABLE IF NOT EXISTS vocab (
                id INTEGER PRIMARY KEY,
                vocab TEXT NOT NULL UNIQUE,
                df INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS fuzzy_index (
                tu_id INTEGER NOT NULL REFERENCES tus(id) ON DELETE CASCADE,
                ids BLOB NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_fuzzy_tu ON fuzzy_index (tu_id);
            "#,
        )?;
        // context column for CM matches: new databases need the column and
        // index, older ones are migrated best-effort
        let _ = conn.execute("ALTER TABLE tus ADD COLUMN prev_hash INTEGER NOT NULL DEFAULT 0", []);
        let _ = conn.execute_batch("CREATE INDEX IF NOT EXISTS idx_tus_prev ON tus (prev_hash)");
        Ok(())
    }

    // ---- storage ----

    // ---- TM maintenance ----

    /// Paged TU listing with optional substring filter.
    pub fn list(
        &self,
        query: &str,
        offset: usize,
        limit: usize,
    ) -> Result<(usize, Vec<(i64, String, String, u32)>)> {
        let (total, items) = if query.trim().is_empty() {
            let total: usize = self
                .conn
                .query_row("SELECT COUNT(*) FROM tus", [], |r| r.get(0))
                .map_err(|e| anyhow::anyhow!(e))?;
            let mut stmt = self.conn.prepare(
                "SELECT id, source_text, target_text, usage_counter FROM tus ORDER BY id LIMIT ?1 OFFSET ?2",
            )?;
            let rows = stmt.query_map(params![limit, offset], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?;
            let items = rows
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| anyhow::anyhow!(e))?;
            (total, items)
        } else {
            let pat = format!("%{}%", query.trim());
            let total: usize = self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM tus WHERE source_text LIKE ?1 OR target_text LIKE ?1",
                    params![pat],
                    |r| r.get(0),
                )
                .map_err(|e| anyhow::anyhow!(e))?;
            let mut stmt = self.conn.prepare(
                "SELECT id, source_text, target_text, usage_counter FROM tus
                 WHERE source_text LIKE ?1 OR target_text LIKE ?1 ORDER BY id LIMIT ?2 OFFSET ?3",
            )?;
            let rows = stmt.query_map(params![pat, limit, offset], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?;
            let items = rows
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| anyhow::anyhow!(e))?;
            (total, items)
        };
        Ok((total, items))
    }

    pub fn edit_target(&self, id: i64, target: &str) -> Result<()> {
        self.conn
            .execute(
                "UPDATE tus SET target_text = ?1 WHERE id = ?2",
                params![target.trim(), id],
            )
            .map_err(|e| anyhow::anyhow!(e))?;
        Ok(())
    }

    pub fn delete_tus(&self, ids: &[i64]) -> Result<usize> {
        let mut n = 0usize;
        for id in ids {
            n += self
                .conn
                .execute("DELETE FROM tus WHERE id = ?1", params![id])
                .map_err(|e| anyhow::anyhow!(e))?;
        }
        Ok(n)
    }

    /// Remove duplicates (same source and target), keep the earliest TU.
    pub fn dedupe(&self) -> Result<usize> {
        let removed = self
            .conn
            .execute(
                "DELETE FROM tus WHERE id NOT IN (
                    SELECT MIN(id) FROM tus GROUP BY source_hash, target_text
                 )",
                [],
            )
            .map_err(|e| anyhow::anyhow!(e))?;
        Ok(removed)
    }

    pub fn add_tu(&self, tu: &TranslationUnit) -> Result<i64> {
        let text = tu.source.text();
        let hash = exact_hash(&text);
        self.conn.execute(
            "INSERT INTO tus (source_text, target_text, source_hash, creation_user, change_user, usage_counter, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                text,
                tu.target.text(),
                hash,
                tu.creation_user,
                tu.change_user,
                tu.usage_counter,
                tu.status,
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Add a confirmed pair with previous-segment context (for CM matching).
    pub fn add_pair_with_context(
        &self,
        source: &str,
        target: &str,
        prev_source: Option<&str>,
    ) -> Result<i64> {
        let prev_hash = prev_source.map(exact_hash).unwrap_or(0);
        self.conn.execute(
            "INSERT INTO tus (source_text, target_text, source_hash, prev_hash,
                              creation_user, change_user, usage_counter, status)
             VALUES (?1, ?2, ?3, ?4, '', '', 0, '')",
            params![source.trim(), target.trim(), exact_hash(source), prev_hash],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Context match: exact source AND the same previous segment.
    /// Returns a Match scored 102 (Trados CM convention).
    pub fn cm_match(&self, source: &str, prev_source: &str) -> Result<Option<Match>> {
        let hash = exact_hash(source);
        let prev = exact_hash(prev_source);
        let mut stmt = self.conn.prepare(
            "SELECT id, source_text, target_text, usage_counter FROM tus
             WHERE source_hash = ?1 AND prev_hash = ?2 AND target_text != ''
             ORDER BY usage_counter DESC LIMIT 1",
        )?;
        let mut rows = stmt
            .query_map(params![hash, prev], |r| {
                Ok(Match {
                    tu_id: r.get(0)?,
                    source_text: r.get(1)?,
                    target_text: r.get(2)?,
                    score: 102.0,
                    penalties: vec![("context match".to_string(), 0.0)],
                    usage_counter: r.get(3)?,
                })
            })?;
        match rows.next() {
            Some(m) => Ok(Some(m?)),
            None => Ok(None),
        }
    }

    pub fn add_tus(&self, tus: &[TranslationUnit]) -> Result<usize> {
        let mut stmt = self.conn.prepare(
            "INSERT INTO tus (source_text, target_text, source_hash, creation_user, change_user, usage_counter, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for tu in tus {
            let text = tu.source.text();
            stmt.execute(params![
                text,
                tu.target.text(),
                exact_hash(&text),
                tu.creation_user,
                tu.change_user,
                tu.usage_counter,
                tu.status,
            ])?;
        }
        Ok(tus.len())
    }

    /// Store a metadata key (e.g. source_language / target_language).
    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        let r = self.conn.query_row(
            "SELECT value FROM meta WHERE key = ?1",
            params![key],
            |row| row.get(0),
        );
        match r {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn tu_count(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM tus", [], |r| r.get(0))?)
    }

    /// Rebuild vocab + fuzzy index from tus and persist. Call after bulk import.
    pub fn reindex(&self) -> Result<()> {
        let mut vocab: HashMap<String, u32> = HashMap::new(); // surface -> id
        let mut df: Vec<u32> = Vec::new();
        let mut rows: Vec<(i64, Vec<u32>)> = Vec::new();

        {
            let mut stmt = self.conn.prepare("SELECT id, source_text FROM tus ORDER BY id")?;
            let mut it = stmt.query([])?;
            while let Some(r) = it.next()? {
                let id: i64 = r.get(0)?;
                let text: String = r.get(1)?;
                let tokens = tokenize(&text);
                let mut ids = Vec::with_capacity(tokens.len());
                for t in tokens {
                    let next_id = df.len() as u32;
                    let vid = match vocab.get(&t.surface) {
                        Some(v) => *v,
                        None => {
                            vocab.insert(t.surface.clone(), next_id);
                            df.push(0);
                            next_id
                        }
                    };
                    df[vid as usize] += 1;
                    ids.push(vid);
                }
                rows.push((id, ids));
            }
        }

        self.conn.execute("DELETE FROM vocab", [])?;
        self.conn.execute("DELETE FROM fuzzy_index", [])?;

        {
            let mut stmt =
                self.conn
                    .prepare("INSERT INTO vocab (id, vocab, df) VALUES (?1, ?2, ?3)")?;
            for (surface, vid) in &vocab {
                stmt.execute(params![vid, surface, df[*vid as usize]])?;
            }
        }
        {
            let mut stmt =
                self.conn
                    .prepare("INSERT INTO fuzzy_index (tu_id, ids) VALUES (?1, ?2)")?;
            for (id, ids) in &rows {
                let blob: Vec<u8> = ids.iter().flat_map(|v| v.to_le_bytes()).collect();
                stmt.execute(params![id, blob])?;
            }
        }
        Ok(())
    }

    /// Load the fuzzy index into memory for fast search.
    pub fn load_index(&mut self) -> Result<()> {
        let mut arena = Vec::new();
        let mut ranges = Vec::new();
        let mut tu_ids = Vec::new();
        let mut df = Vec::new();
        let mut vocab = HashMap::new();

        {
            let mut stmt = self.conn.prepare("SELECT id, vocab, df FROM vocab")?;
            let mut it = stmt.query([])?;
            while let Some(r) = it.next()? {
                let id: u32 = r.get(0)?;
                let word: String = r.get(1)?;
                let doc_freq: u32 = r.get(2)?;
                vocab.insert(word, id);
                df.push(doc_freq);
            }
        }
        {
            let mut stmt = self.conn.prepare("SELECT tu_id, ids FROM fuzzy_index ORDER BY tu_id")?;
            let mut it = stmt.query([])?;
            while let Some(r) = it.next()? {
                let tu: i64 = r.get(0)?;
                let blob: Vec<u8> = r.get(1)?;
                let start = arena.len();
                for chunk in blob.chunks_exact(4) {
                    arena.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
                }
                ranges.push((start, arena.len()));
                tu_ids.push(tu);
            }
        }
        self.index = Some(FuzzyIndex {
            tu_ids,
            arena,
            ranges,
            df,
            vocab,
        });
        Ok(())
    }

    // ---- search ----

    /// Exact match lookup (Trados "Exact" bucket): hash lookup, score 100.
    pub fn exact_match(&self, source: &str) -> Result<Vec<Match>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, source_text, target_text, usage_counter FROM tus WHERE source_hash = ?1",
        )?;
        let rows = stmt.query_map(params![exact_hash(source)], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, u32>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (tu_id, s, t, usage_counter) = row?;
            out.push(Match {
                tu_id,
                source_text: s,
                target_text: t,
                score: 100.0,
                penalties: Vec::new(),
                usage_counter,
            });
        }
        Ok(out)
    }

    /// Fuzzy search: preselect candidates by rare-token overlap, score in parallel.
    pub fn fuzzy_search(&self, source: &str, min_score: f32, limit: usize) -> Result<Vec<Match>> {
        let index = self
            .index
            .as_ref()
            .context("fuzzy index not loaded — call load_index()")?;

        let qtokens = tokenize(source);
        let qids: Vec<u32> = qtokens
            .iter()
            .filter_map(|t| index.vocab.get(&t.surface).copied())
            .collect();

        let candidates = index.candidates(&qids, 4096);

        let mut out: Vec<Match> = candidates
            .into_par_iter()
            .filter_map(|i| {
                let ids = index.ids(i);
                let (score, penalties) = score_tu(&qtokens, &qids, ids, source);
                if score >= min_score {
                    Some((index.tu_ids[i], score, penalties))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|(tu_id, score, penalties)| {
                self.conn
                    .query_row(
                        "SELECT source_text, target_text, usage_counter FROM tus WHERE id = ?1",
                        params![tu_id],
                        |r| {
                            Ok(Match {
                                tu_id,
                                source_text: r.get(0)?,
                                target_text: r.get(1)?,
                                score,
                                penalties: penalties.clone(),
                                usage_counter: r.get(2)?,
                            })
                        },
                    )
                    .ok()
            })
            .collect();

        out.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        out.truncate(limit);
        Ok(out)
    }

    /// Concordance search: find TUs whose source contains `query`
    /// (case-insensitive). Returns (source, target) pairs.
    pub fn concordance_search(&self, query: &str, limit: usize) -> Result<Vec<(String, String)>> {
        let pattern = format!("%{}%", query.trim().to_lowercase().replace('%', "\\%").replace('_', "\\_"));
        let mut stmt = self.conn.prepare(
            "SELECT source_text, target_text FROM tus
             WHERE source_text LIKE ?1 ESCAPE '\\'
             ORDER BY usage_counter DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![pattern, limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn iter_tus(&self) -> Result<Vec<StoredTu>> {        let mut stmt = self.conn.prepare(
            "SELECT id, source_text, target_text, usage_counter FROM tus ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(StoredTu {
                id: r.get(0)?,
                source_text: r.get(1)?,
                target_text: r.get(2)?,
                usage_counter: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }
}

/// Exact-match hash: stable FNV-1a on trimmed lowercase text (like Trados's source_hash).
pub fn exact_hash(text: &str) -> i64 {
    let normalized = text.trim().to_lowercase();
    let mut h: u64 = 0xcbf29ce484222325;
    for b in normalized.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h as i64
}

/// Score one candidate TU against the query: 0..=100 with Trados-style penalties.
fn score_tu(
    qtokens: &[cat_core::Token],
    qids: &[u32],
    tu_ids: &[u32],
    source: &str,
) -> (f32, Vec<(String, f32)>) {
    // 1. lexical overlap: multiset intersection -> F1 (harmonic recall/precision)
    let mut qbag: HashMap<u32, i32> = HashMap::new();
    for id in qids {
        *qbag.entry(*id).or_default() += 1;
    }
    let mut inter = 0i32;
    for id in tu_ids {
        if let Some(c) = qbag.get_mut(id) {
            if *c > 0 {
                *c -= 1;
                inter += 1;
            }
        }
    }
    let qtotal = qids.len().max(1) as f32;
    let tu_total = tu_ids.len().max(1) as f32;
    let recall = inter as f32 / qtotal;
    let precision = inter as f32 / tu_total;
    let f1 = 2.0 * recall * precision / (recall + precision).max(1e-9);
    let mut score = 100.0 * f1;

    let mut penalties: Vec<(String, f32)> = Vec::new();

    // 2a. length-ratio divergence penalty
    let ratio = qtotal / tu_total;
    if ratio > 1.25 || ratio < 0.8 {
        let p = ((ratio - 1.0).abs() * 20.0).min(8.0);
        penalties.push(("length".to_string(), p));
        score -= p;
    }

    // 2b. number mismatch penalty (dates, codes, prices are strong signals)
    let q_nums = source
        .split_whitespace()
        .filter(|w| w.chars().any(|c| c.is_numeric()))
        .count();
    let q_num = q_nums as f32;
    let covered_nums = qtokens
        .iter()
        .filter(|t| t.has_digit)
        .filter(|t| qids.iter().any(|_| true) && tu_ids.len() > 0 && t.has_digit && {
            // does any TU token (by vocab id) match this query token?
            qbag.iter().any(|(id, c)| {
                *c > 0 && tu_ids.contains(id)
            })
        })
        .count() as f32;
    if q_num > 0.0 && covered_nums < q_num {
        let p = ((q_num - covered_nums) * 5.0).min(15.0);
        penalties.push(("numbers".to_string(), p));
        score -= p;
    }

    (score.clamp(0.0, 99.99), penalties) // exact 100 only via exact_match
}

#[cfg(test)]
mod tests {
    use super::*;
    use cat_core::{InlineTag, Segment, SegmentElement};

    fn tu(src: &str, tgt: &str) -> TranslationUnit {
        TranslationUnit {
            source: Segment::from_text(src),
            target: Segment::from_text(tgt),
            creation_user: "test".into(),
            creation_date: None,
            change_user: "test".into(),
            usage_counter: 1,
            status: Some("Translated".into()),
        }
    }

    #[test]
    fn context_match_requires_prev() {
        let dir = std::env::temp_dir().join(format!("catm-cm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("cm.catdb");
        let tm = TranslationMemory::open(db.to_str().unwrap()).unwrap();
        tm.add_pair_with_context("Hello world", "Привет мир", Some("Good morning."))
            .unwrap();
        // same source, same previous segment -> CM 102%
        let m = tm.cm_match("Hello world", "Good morning.").unwrap();
        assert!(m.is_some());
        assert!((m.as_ref().unwrap().score - 102.0).abs() < 0.01);
        // same source, different previous -> no CM
        let m2 = tm.cm_match("Hello world", "Other context.").unwrap();
        assert!(m2.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn exact_match_roundtrip() {
        let tm = TranslationMemory::in_memory().unwrap();
        tm.add_tu(&tu("Hello world", "Привет мир")).unwrap();
        tm.add_tu(&tu("Goodbye world", "Прощай мир")).unwrap();
        let m = tm.exact_match("hello world ").unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].score, 100.0);
        assert_eq!(m[0].target_text, "Привет мир");
    }

    #[test]
    fn fuzzy_finds_neighbour() {
        let mut tm = TranslationMemory::in_memory().unwrap();
        for (s, t) in [
            ("Address: NOVI SAD, ZADRUZNA 30", "Адрес: НОВЫЙ САД, ЗАДРУЖНА, 30"),
            ("Address: BELGRADE, KNEZA MILOSA 15", "Адрес: БЕЛГРАД, КНЕЗА МИЛОША, 15"),
            ("Tel: +381640405439", "Тел.: +381640405439"),
            ("DATE: 03.10.2024", "ДАТА: 03.10.2024"),
            ("Country: Russia", "Страна: Россия"),
        ] {
            tm.add_tu(&tu(s, t)).unwrap();
        }
        tm.reindex().unwrap();
        tm.load_index().unwrap();
        let m = tm.fuzzy_search("Address: NOVI SAD, ZADRUZNA 31", 30.0, 5).unwrap();
        assert!(!m.is_empty());
        assert_eq!(m[0].target_text, "Адрес: НОВЫЙ САД, ЗАДРУЖНА, 30");
        assert!(m[0].score > 70.0);
    }

    #[test]
    fn segment_tags_are_preserved() {
        let seg = Segment {
            elements: vec![
                SegmentElement::Text("Click ".into()),
                SegmentElement::Tag(InlineTag::Opening { id: 1, name: "b".into() }),
                SegmentElement::Text("here".into()),
                SegmentElement::Tag(InlineTag::Closing { id: 1, name: "b".into() }),
            ],
        };
        assert_eq!(seg.text(), "Click here");
        assert_eq!(seg.to_string(), "Click {b}here{b}");
    }
}
