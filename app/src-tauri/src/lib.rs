//! Tauri commands exposing the CAT engine to the UI.

use cat_formats::{read_sdlxliff, write_sdlxliff};
use cat_sdltm::SdlTmReader;
use cat_tm::{Match, TranslationMemory};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::State;

/// Open TMs, keyed by absolute path.
struct TmStore(Mutex<HashMap<String, TranslationMemory>>);

fn tm_path(path: &str) -> PathBuf {
    PathBuf::from(path)
}

fn with_tm<F, T>(store: &TmStore, path: &str, f: F) -> Result<T, String>
where
    F: FnOnce(&mut TranslationMemory) -> Result<T, String>,
{
    let mut map = store.0.lock().map_err(|e| e.to_string())?;
    let key = tm_path(path)
        .canonicalize()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| path.to_string());
    let tm = map.entry(key.clone()).or_insert_with(|| {
        TranslationMemory::open(&key).expect("failed to open TM")
    });
    f(tm)
}

// ---- DTOs ----

#[derive(Serialize)]
pub struct TmInfo {
    pub tu_count: i64,
}

#[derive(Serialize)]
pub struct SegmentDto {
    pub unit_id: String,
    pub seg_id: String,
    pub source: String,
    pub target: Option<String>,
    pub comment: Option<String>,
        status: Option<String>,
}

#[derive(Serialize)]
pub struct DocumentDto {
    pub source_lang: String,
    pub target_lang: String,
    pub original: Option<String>,
    pub segments: Vec<SegmentDto>,
}

// ---- commands ----

#[tauri::command]
fn tm_open(path: String, store: State<TmStore>) -> Result<TmInfo, String> {
    if !Path::new(&path).exists() {
        return Err(format!("file not found: {}", path));
    }
    TranslationMemory::open(&path).map_err(|e| e.to_string())?;
    with_tm(&store, &path, |tm| {
        Ok(TmInfo {
            tu_count: tm.tu_count().map_err(|e| e.to_string())?,
        })
    })
}

#[tauri::command]
fn tm_search(
    path: String,
    query: String,
    min_score: f32,
    limit: usize,
    store: State<TmStore>,
) -> Result<Vec<Match>, String> {
    tm_search_inner(&path, &query, min_score, limit, &store)
}

fn tm_search_inner(
    path: &str,
    query: &str,
    min_score: f32,
    limit: usize,
    store: &State<TmStore>,
) -> Result<Vec<Match>, String> {
    with_tm(store, path, |tm| {
        tm.load_index().map_err(|e| e.to_string())?;
        let mut matches = tm
            .fuzzy_search(query, min_score, limit)
            .map_err(|e| e.to_string())?;
        if matches.is_empty() || matches[0].score < 100.0 {
            for m in tm.exact_match(query).map_err(|e| e.to_string())? {
                matches.insert(0, m);
            }
        }
        Ok(matches)
    })
}

#[tauri::command]
fn tm_import_sdltm(src: String, dst: String) -> Result<String, String> {
    let reader = SdlTmReader::open(&src).map_err(|e| e.to_string())?;
    let info = reader.info().map_err(|e| e.to_string())?;
    let tus = reader.read_tus().map_err(|e| e.to_string())?;
    let n = tus.len();
    let tm = TranslationMemory::open(&dst).map_err(|e| e.to_string())?;
    tm.add_tus(&tus).map_err(|e| e.to_string())?;
    tm.reindex().map_err(|e| e.to_string())?;
    tm.set_meta("source_language", &info.source_language.0)
        .map_err(|e| e.to_string())?;
    tm.set_meta("target_language", &info.target_language.0)
        .map_err(|e| e.to_string())?;
    tm.set_meta("tm_name", &info.name).map_err(|e| e.to_string())?;
    Ok(format!("Imported {} TUs", n))
}

#[tauri::command]
fn tm_import_tmx(src: String, dst: String) -> Result<String, String> {
    let doc = cat_formats::read_tmx(&src).map_err(|e| e.to_string())?;
    let tus = cat_formats::doc_to_tus(&doc);
    let n = tus.len();
    let tm = TranslationMemory::open(&dst).map_err(|e| e.to_string())?;
    tm.add_tus(&tus).map_err(|e| e.to_string())?;
    tm.reindex().map_err(|e| e.to_string())?;
    tm.set_meta("source_language", &doc.source_lang)
        .map_err(|e| e.to_string())?;
    tm.set_meta("target_language", &doc.target_lang)
        .map_err(|e| e.to_string())?;
    Ok(format!("Imported {} TUs", n))
}

#[tauri::command]
fn read_bilingual(path: String, sentences: Option<bool>) -> Result<DocumentDto, String> {
    let mut doc = read_sdlxliff(&path).map_err(|e| e.to_string())?;
    if sentences.unwrap_or(false) {
        doc = doc.split_into_sentences();
    }
    let source_lang = doc.source_lang.clone();
    let target_lang = doc.target_lang.clone();
    let original = doc.original.clone();
    Ok(DocumentDto {
        source_lang,
        target_lang,
        original,
        segments: doc
            .iter_segments()
            .map(|(u, s)| SegmentDto {
                unit_id: u.id.clone(),
                seg_id: s.id.clone(),
                source: cat_formats::elements_to_display(&s.source.elements),
                target: s
                    .target
                    .as_ref()
                    .map(|t| cat_formats::elements_to_display(&t.elements)),
                status: s.status.clone(),
                comment: s.comment.clone(),
            })
            .collect(),
    })
}

#[tauri::command]
fn write_bilingual(path: String, overrides: Vec<SegmentOverride>) -> Result<String, String> {
    let mut doc = read_sdlxliff(&path).map_err(|e| e.to_string())?;
    let find = |id: &str| -> Option<(Option<String>, Option<String>)> {
        overrides
            .iter()
            .find(|o| o.seg_id == id)
            .map(|o| (o.target.clone(), o.comment.clone()))
    };
    let out_path = overrides
        .iter()
        .find_map(|o| o.save_path.clone())
        .unwrap_or_else(|| path.clone());
    for seg in doc.iter_segments_mut() {
        if let Some((t, c)) = find(&seg.id) {
            if let Some(t) = t {
                seg.target = Some(display_text_to_segment(&t));
            }
            if let Some(c) = c {
                seg.comment = if c.trim().is_empty() { None } else { Some(c) };
            }
        }
    }
    write_sdlxliff(&doc, &out_path).map_err(|e| e.to_string())?;
    Ok(out_path)
}

/// Rebuild a Segment from display text where tags appear as {name}.
/// Pairing heuristic: "/"-prefix closes the last unmatched opening tag,
/// others open a pair; unmatched ones become placeholders.
fn display_text_to_segment(text: &str) -> cat_core::Segment {
    use cat_core::{InlineTag, SegmentElement};
    let mut elements: Vec<SegmentElement> = Vec::new();
    let mut opens: Vec<(u32, String)> = Vec::new();
    let mut next_id = 1u32;

    let mut plain = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        plain.push_str(&rest[..start]);
        if let Some(end_rel) = rest[start..].find('}') {
            let name = rest[start + 1..start + end_rel].trim().to_string();
            rest = &rest[start + end_rel + 1..];
            if !plain.is_empty() {
                elements.push(SegmentElement::Text(std::mem::take(&mut plain)));
            }
            if name.is_empty() {
                continue;
            }
            if let Some(stripped) = name.strip_prefix('/') {
                // closing
                let (id, _) = opens.pop().unwrap_or((next_id, stripped.to_string()));
                elements.push(SegmentElement::Tag(InlineTag::Closing {
                    id,
                    name: name.clone(),
                }));
            } else {
                let id = next_id;
                next_id += 1;
                opens.push((id, name.clone()));
                elements.push(SegmentElement::Tag(InlineTag::Opening { id, name }));
            }
        } else {
            plain.push('{');
            rest = &rest[start + 1..];
        }
    }
    plain.push_str(rest);
    if !plain.is_empty() {
        elements.push(SegmentElement::Text(plain));
    }
    cat_core::Segment { elements }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentOverride {
    pub seg_id: String,
    pub target: Option<String>,
    pub comment: Option<String>,
    /// Where to save; taken from the first entry.
    pub save_path: Option<String>,
}

/// One segment for a full-document rebuild (merge/split era).
#[derive(serde::Deserialize)]
pub struct FullSeg {
    pub source: String,
    pub target: Option<String>,
    pub status: Option<String>,
    pub comment: Option<String>,
}

#[tauri::command]
fn write_full(path: String, segments: Vec<FullSeg>) -> Result<String, String> {
    let lower = path.to_lowercase();
    let is_xliff = lower.ends_with(".xlf") || lower.ends_with(".xliff") || lower.ends_with(".mqxliff");
    let doc_source = if is_xliff {
        path.clone()
    } else {
        path.clone()
    };
    let old = if is_xliff {
        cat_formats::xliff::read_xliff(&doc_source).map_err(|e| e.to_string())?
    } else {
        read_sdlxliff(&path).map_err(|e| e.to_string())?
    };
    let version = if is_xliff {
        old.format.as_str()
    } else {
        "sdlxliff"
    };
    let mut doc = old.clone();
    let mut units = Vec::new();
    for (i, fs) in segments.iter().enumerate() {
        let source = display_text_to_segment(&fs.source);
        let target = fs
            .target
            .as_ref()
            .filter(|t| !t.trim().is_empty())
            .map(|t| display_text_to_segment(t));
        units.push(cat_formats::TransUnit {
            id: format!("u{}", i + 1),
            para_source: fs.source.clone(),
            segments: vec![cat_formats::BiSegment {
                id: "1".into(),
                source,
                target,
                status: fs.status.clone(),
                comment: fs.comment.clone(),
            }],
        });
    }
    doc.units = units;
    match version {
        "xliff20" => cat_formats::xliff::write_xliff20(&doc, &path).map_err(|e| e.to_string())?,
        "xliff12" => cat_formats::xliff::write_xliff12(&doc, &path).map_err(|e| e.to_string())?,
        _ => write_sdlxliff(&doc, &path).map_err(|e| e.to_string())?,
    }
    Ok(path.clone())
}

#[tauri::command]
fn tm_concordance(path: String, query: String, limit: usize, store: State<TmStore>) -> Result<Vec<ConcordanceRow>, String> {
    with_tm(&store, &path, |tm| {
        let rows = tm
            .concordance_search(&query, limit)
            .map_err(|e| e.to_string())?;
        Ok(rows
            .into_iter()
            .map(|(s, t)| ConcordanceRow {
                source: s,
                target: t,
            })
            .collect())
    })
}

#[derive(Serialize)]
pub struct ConcordanceRow {
    pub source: String,
    pub target: String,
}

#[tauri::command]
fn tm_count(path: String, store: State<TmStore>) -> Result<i64, String> {
    with_tm(&store, &path, |tm| tm.tu_count().map_err(|e| e.to_string()))
}

#[tauri::command]
fn doc_qa(path: String) -> Result<Vec<cat_qa::QaIssue>, String> {
    let doc = read_sdlxliff(&path).map_err(|e| e.to_string())?;
    Ok(cat_qa::check_doc(&doc))
}

#[derive(serde::Serialize)]
pub struct PretranslateStats {
    pub total: usize,
    pub filled: usize,
    pub exact: usize,
    pub saved_to: String,
}

#[tauri::command]
fn pretranslate(
    path: String,
    tm_path: String,
    threshold: f32,
    store: State<TmStore>,
) -> Result<PretranslateStats, String> {
    let mut doc = read_sdlxliff(&path).map_err(|e| e.to_string())?;
    let mut total = 0usize;
    let mut filled = 0usize;
    let mut exact = 0usize;

    // snapshot TM matches on one locked TM (avoid holding lock while editing)
    let mut targets: Vec<(usize, String, Option<(String, f32)>)> = Vec::new();
    {
        let mut map = store.0.lock().map_err(|e| e.to_string())?;
        let key = crate::tm_path(&tm_path)
            .canonicalize()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| tm_path.clone());
        let tm_key = key;
        let tm = map
            .entry(tm_key.clone())
            .or_insert_with(|| TranslationMemory::open(&tm_key).expect("failed to open TM"));
        tm.load_index().map_err(|e| e.to_string())?;

        for (idx, seg) in doc.iter_segments_mut().enumerate() {
            if seg.target.is_some() {
                continue;
            }
            let src = cat_formats::elements_to_display(&seg.source.elements);
            if src.trim().is_empty() {
                continue;
            }
            total += 1;
            let mut matches = tm
                .fuzzy_search(&src, threshold, 1)
                .map_err(|e| e.to_string())?;
            if matches.is_empty() || matches[0].score < 100.0 {
                for m in tm.exact_match(&src).map_err(|e| e.to_string())? {
                    matches.insert(0, m);
                }
            }
            let best = matches.first().and_then(|m| {
                (m.score >= threshold).then(|| (m.target_text.clone(), m.score))
            });
            targets.push((idx, src, best));
        }
    }

    for (idx, _src, best) in &targets {
        if let Some((tgt, score)) = best {
            let seg = doc
                .iter_segments_mut()
                .nth(*idx)
                .expect("segment disappeared");
            seg.target = Some(display_text_to_segment(tgt));
            seg.status = Some(if *score >= 99.9 {
                exact += 1;
                cat_formats::STATUS_TRANSLATED.to_string()
            } else {
                cat_formats::STATUS_DRAFT.to_string()
            });
            filled += 1;
        }
    }

    let saved = PathBuf::from(&path);
    let out_path = saved.with_extension("").display().to_string() + "-pretrans.sdlxliff";
    write_sdlxliff(&doc, &out_path).map_err(|e| e.to_string())?;
    Ok(PretranslateStats {
        total,
        filled,
        exact,
        saved_to: out_path,
    })
}

#[tauri::command]
fn read_text_file(path: String) -> Result<String, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(&path).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    f.take(10 * 1024 * 1024)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

#[tauri::command]
fn pick_file(filter_name: String, extensions: Vec<String>) -> Result<Option<String>, String> {
    let mut f = rfd::FileDialog::new().set_title(&filter_name);
    if !extensions.is_empty() {
        let exts: Vec<&str> = extensions.iter().map(|s| s.as_str()).collect();
        f = f.add_filter(&filter_name, &exts);
    }
    Ok(f.pick_file().map(|p| p.display().to_string()))
}

#[tauri::command]
fn app_data_dir() -> Result<String, String> {
    let base = std::env::var("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .or_else(|_| std::env::var("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share")))
        .map_err(|_| "нет домашней папки".to_string())?;
    Ok(base.join("Grumpy CAT").display().to_string())
}

#[tauri::command]
fn download_dictionary(url: String, dest: String) -> Result<String, String> {
    use std::io::Write;
    if !url.starts_with("https://") {
        return Err("только https".into());
    }
    let resp = ureq::get(&url)
        .timeout(std::time::Duration::from_secs(60))
        .call()
        .map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    std::io::Read::read_to_end(&mut resp.into_reader(), &mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() < 64 {
        return Err("файл слишком мал — вероятно, ошибка загрузки".into());
    }
    if let Some(dir) = std::path::Path::new(&dest).parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut f = std::fs::File::create(&dest).map_err(|e| e.to_string())?;
    f.write_all(&buf).map_err(|e| e.to_string())?;
    Ok(format!("{} байт", buf.len()))
}

/// Look for already-installed LibreOffice dictionaries.
#[tauri::command]
fn detect_libreoffice_dicts() -> Vec<String> {
    let mut found = Vec::new();
    let roots = [
        "C:////Program Files////LibreOffice////share////extensions",
        "C:////Program Files (x86)////LibreOffice////share////extensions",
    ];
    for root in roots {
        let base = std::path::Path::new(root);
        if let Ok(dirs) = std::fs::read_dir(base) {
            for d in dirs.flatten() {
                for name in ["ru_RU.dic", "en_US.dic", "en_GB.dic"] {
                    let p = d.path().join(&name);
                    if p.exists() {
                        found.push(p.display().to_string());
                    }
                }
            }
        }
    }
    found
}

/// Import a Trados (.sdlppx) or memoQ (.mqxlz) package: extract into dest_dir.
/// Batch pretranslate every bilingual file in a folder from one TM.
#[tauri::command]
fn pretranslate_folder(
    folder: String,
    tm_path: String,
    threshold: f32,
    store: State<TmStore>,
) -> Result<Vec<(String, usize, usize)>, String> {
    let mut results = Vec::new();
    let mut files = Vec::new();
    let rd = std::fs::read_dir(&folder).map_err(|e| e.to_string())?;
    for e in rd.flatten() {
        let p = e.path();
        let low = p.display().to_string().to_lowercase();
        if low.ends_with(".sdlxliff") || low.ends_with(".xlf") || low.ends_with(".xliff") {
            files.push(p);
        }
    }
    files.sort();
    for p in files {
        match pretranslate(p.display().to_string(), tm_path.clone(), threshold, store.clone()) {
            Ok(stats) => results.push((p.display().to_string(), stats.filled, stats.total)),
            Err(e) => results.push((format!("{} (ошибка: {})", p.display(), e), usize::MAX, 0)),
        }
    }
    Ok(results)
}

#[tauri::command]
fn pkg_import(pkg_path: String, dest_dir: String) -> Result<Vec<String>, String> {
    use std::io::Read;
    let f = std::fs::File::open(&pkg_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    let mut docs = Vec::new();
    std::fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(|e| e.to_string())?;
        let rel = file.name().to_string();
        let out_path = std::path::Path::new(&dest_dir).join(&rel);
        if file.is_dir() {
            std::fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(dir) = out_path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let mut buf = Vec::new();
        file.read_to_end(&mut buf).map_err(|e| e.to_string())?;
        std::fs::write(&out_path, &buf).map_err(|e| e.to_string())?;
        let low = rel.to_lowercase();
        if low.ends_with(".sdlxliff") || low.ends_with(".mqxliff") || low.ends_with(".xlf") {
            docs.push(out_path.display().to_string());
        }
    }
    Ok(docs)
}

/// Export a return package: re-zip the translated files from project_dir.
#[tauri::command]
fn pkg_export_return(pkg_path: String, project_dir: String, out_path: String) -> Result<String, String> {
    use std::io::{Read, Write};
    // enumerate original member names
    let f = std::fs::File::open(&pkg_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    let mut names: Vec<String> = Vec::new();
    for i in 0..zip.len() {
        let file = zip.by_index(i).map_err(|e| e.to_string())?;
        names.push(file.name().to_string());
    }
    let out = std::fs::File::create(&out_path).map_err(|e| e.to_string())?;
    let mut zw = zip::ZipWriter::new(out);
    let opts: zip::write::FileOptions<'_, ()> =
        zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut included = 0usize;
    for rel in &names {
        let p = std::path::Path::new(&project_dir).join(rel);
        if !p.exists() {
            continue;
        }
        let mut buf = Vec::new();
        std::fs::File::open(&p)
            .and_then(|mut f| f.read_to_end(&mut buf))
            .map_err(|e| e.to_string())?;
        zw.start_file(rel.as_str(), opts.clone())
            .map_err(|e| e.to_string())?;
        zw.write_all(&buf).map_err(|e| e.to_string())?;
        included += 1;
    }
    zw.finish().map_err(|e| e.to_string())?;
    Ok(format!("{} файлов", included))
}

#[tauri::command]
fn tm_export_tmx(path: String, out_path: String, store: State<TmStore>) -> Result<String, String> {
    use cat_tm::TranslationMemory;
    let mut map = store.0.lock().map_err(|e| e.to_string())?;
    let key = crate::tm_path(&path)
        .canonicalize()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| path.clone());
    let tm = map
        .entry(key.clone())
        .or_insert_with(|| TranslationMemory::open(&key).expect("failed to open TM"));
    let tus = tm.iter_tus().map_err(|e| e.to_string())?;
    let mut doc = cat_formats::BilingualDoc {
        format: "tmx".into(),
        source_lang: tm
            .get_meta("source_language")
            .map_err(|e| e.to_string())?
            .unwrap_or_else(|| "en".into()),
        target_lang: tm
            .get_meta("target_language")
            .map_err(|e| e.to_string())?
            .unwrap_or_else(|| "ru".into()),
        original: None,
        units: Vec::new(),
    };
    for tu in &tus {
        doc.units.push(cat_formats::TransUnit {
            id: format!("u{}", tu.id),
            para_source: tu.source_text.clone(),
            segments: vec![cat_formats::BiSegment {
                id: "1".into(),
                source: cat_core::Segment {
                    elements: vec![cat_core::SegmentElement::Text(tu.source_text.clone())],
                },
                target: Some(cat_core::Segment {
                    elements: vec![cat_core::SegmentElement::Text(tu.target_text.clone())],
                }),
                status: None,
                comment: None,
            }],
        });
    }
    cat_formats::write_tmx(&doc, &out_path).map_err(|e| e.to_string())?;
    Ok(format!("{} ТУ", tus.len()))
}

/// Monotonic 1:1 sentence alignment (Gale-Church-lite): score by normalized
/// length ratio plus shared-number/anchor-word bonus.
#[tauri::command]
fn read_source_sentences(path: String) -> Result<Vec<String>, String> {
    let low = path.to_lowercase();
    let doc = if low.ends_with(".docx") {
        cat_formats::read_docx(&path).map_err(|e| e.to_string())?
    } else if low.ends_with(".md") || low.ends_with(".markdown") {
        cat_formats::read_markdown(&path).map_err(|e| e.to_string())?
    } else if low.ends_with(".po") {
        cat_formats::read_po(&path).map_err(|e| e.to_string())?
    } else {
        // plain text: one paragraph per line
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        cat_formats::BilingualDoc {
            format: "txt".into(),
            source_lang: "und".into(),
            target_lang: String::new(),
            original: Some(path.clone()),
            units: text
                .lines()
                .filter(|l| !l.trim().is_empty())
                .enumerate()
                .map(|(i, l)| cat_formats::TransUnit {
                    id: format!("u{}", i + 1),
                    para_source: l.to_string(),
                    segments: vec![cat_formats::BiSegment {
                        id: "1".into(),
                        source: cat_core::Segment {
                            elements: vec![cat_core::SegmentElement::Text(l.to_string())],
                        },
                        target: None,
                        status: None,
                        comment: None,
                    }],
                })
                .collect::<Vec<_>>(),
        }
    };
    let doc = doc.split_into_sentences();
    Ok(doc
        .iter_segments()
        .map(|(_u, s)| cat_formats::elements_to_display(&s.source.elements))
        .filter(|t| !t.trim().is_empty())
        .collect())
}

#[tauri::command]
fn align_texts(src_sents: Vec<String>, tgt_sents: Vec<String>) -> Result<Vec<(usize, usize)>, String> {
    Ok(cat_tm::align::align_pairs(&src_sents, &tgt_sents))
}

/// Add aligned pairs into a TM with context.
#[tauri::command]
fn tm_add_aligned(
    path: String,
    pairs: Vec<(String, String)>,
    store: State<TmStore>,
) -> Result<usize, String> {
    let mut map = store.0.lock().map_err(|e| e.to_string())?;
    let key = crate::tm_path(&path)
        .canonicalize()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| path.clone());
    let tm = map
        .entry(key.clone())
        .or_insert_with(|| TranslationMemory::open(&key).expect("failed to open TM"));
    let mut prev: Option<String> = None;
    let mut n = 0usize;
    for (src, tgt) in &pairs {
        tm.add_pair_with_context(src, tgt, prev.as_deref())
            .map_err(|e| e.to_string())?;
        prev = Some(src.clone());
        n += 1;
    }
    Ok(n)
}

#[tauri::command]
fn tm_list(
    path: String,
    query: Option<String>,
    offset: usize,
    limit: usize,
    store: State<TmStore>,
) -> Result<(usize, Vec<(i64, String, String, u32)>), String> {
    with_tm(&store, &path, |tm| {
        tm.list(query.as_deref().unwrap_or(""), offset, limit)
            .map_err(|e| e.to_string())
    })
}

#[tauri::command]
fn tm_edit(path: String, id: i64, target: String, store: State<TmStore>) -> Result<(), String> {
    with_tm(&store, &path, |tm| {
        tm.edit_target(id, &target).map_err(|e| e.to_string())
    })
}

#[tauri::command]
fn tm_delete(path: String, ids: Vec<i64>, store: State<TmStore>) -> Result<usize, String> {
    with_tm(&store, &path, |tm| tm.delete_tus(&ids).map_err(|e| e.to_string()))
}

#[tauri::command]
fn tm_dedupe(path: String, store: State<TmStore>) -> Result<usize, String> {
    with_tm(&store, &path, |tm| tm.dedupe().map_err(|e| e.to_string()))
}

#[tauri::command]
fn deepl_translate(key: String, text: String, target_lang: String) -> Result<String, String> {
    let host = if key.ends_with(":fx") {
        "https://api-free.deepl.com/v2/translate"
    } else {
        "https://api.deepl.com/v2/translate"
    };
    let tl = if target_lang.to_lowercase().starts_with("en") {
        "EN-US".to_string()
    } else {
        target_lang.split('-').next().unwrap_or("ru").to_uppercase()
    };
    let body = serde_json::json!({
        "text": [text],
        "target_lang": tl,
    });
    let resp = ureq::post(host)
        .set("Authorization", &format!("DeepL-Auth-Key {}", key))
        .timeout(std::time::Duration::from_secs(60))
        .send_json(body)
        .map_err(|e| e.to_string())?;
    let j: serde_json::Value = serde_json::from_str(&resp.into_string().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    Ok(j["translations"][0]["text"]
        .as_str()
        .unwrap_or("")
        .to_string())
}

#[tauri::command]
fn google_translate(key: String, text: String, target_lang: String) -> Result<String, String> {
    let tl = target_lang.split('-').next().unwrap_or("ru").to_lowercase();
    let body = serde_json::json!({ "q": text, "target": tl, "format": "text" });
    let resp = ureq::post(&format!(
        "https://translation.googleapis.com/v2/translate?key={}",
        key
    ))
    .timeout(std::time::Duration::from_secs(60))
    .send_json(body)
    .map_err(|e| e.to_string())?;
    let j: serde_json::Value = serde_json::from_str(&resp.into_string().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    Ok(j["data"]["translations"][0]["translatedText"]
        .as_str()
        .unwrap_or("")
        .to_string())
}

#[tauri::command]
fn ms_translate(
    key: String,
    region: String,
    text: String,
    target_lang: String,
) -> Result<String, String> {
    let tl = target_lang.split('-').next().unwrap_or("ru").to_lowercase();
    let body = serde_json::json!([{ "Text": text }]);
    let resp = ureq::post(&format!(
        "https://api.cognitive.microsofttranslator.com/translate?api-version=3.0&to={}",
        tl
    ))
    .set("Ocp-Apim-Subscription-Key", &key)
    .set("Ocp-Apim-Subscription-Region", &region)
    .set("Content-Type", "application/json")
    .timeout(std::time::Duration::from_secs(60))
    .send_json(body)
    .map_err(|e| e.to_string())?;
    let j: serde_json::Value = serde_json::from_str(&resp.into_string().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    Ok(j[0]["translations"][0]["text"].as_str().unwrap_or("").to_string())
}

#[tauri::command]
fn save_text_file(path: String, content: String) -> Result<String, String> {
    if let Some(dir) = std::path::Path::new(&path).parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let bytes = content.replace('\n', "\r\n");
    std::fs::write(&path, bytes.as_bytes()).map_err(|e| e.to_string())?;
    Ok(path)
}

#[tauri::command]
fn tm_cm_match(
    path: String,
    source: String,
    prev_source: String,
    store: State<TmStore>,
) -> Result<Option<cat_tm::Match>, String> {
    with_tm(&store, &path, |tm| {
        tm.load_index().map_err(|e| e.to_string())?;
        tm.cm_match(&source, &prev_source).map_err(|e| e.to_string())
    })
}

#[tauri::command]
fn tm_search_multi(
    paths: Vec<String>,
    query: String,
    min_score: f32,
    limit: usize,
    store: State<TmStore>,
) -> Result<Vec<Match>, String> {
    let mut best: Vec<Match> = Vec::new();
    for p in &paths {
        let path = p.trim().to_string();
        if path.is_empty() {
            continue;
        }
        let rows = tm_search_inner(&path, &query, min_score, limit, &store)?;
        best.extend(rows);
    }
    best.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    best.truncate(limit);
    Ok(best)
}

#[tauri::command]
fn tm_add_pair(
    path: String,
    source: String,
    target: String,
    prev_source: Option<String>,
    store: State<TmStore>,
) -> Result<i64, String> {
    let mut map = store.0.lock().map_err(|e| e.to_string())?;
    let key = crate::tm_path(&path)
        .canonicalize()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| path.clone());
    let tm = map
        .entry(key.clone())
        .or_insert_with(|| TranslationMemory::open(&key).expect("failed to open TM"));
    tm.add_pair_with_context(&source, &target, prev_source.as_deref())
        .map_err(|e| e.to_string())
}

/// Add every translated segment of the document to the TM with context.
#[tauri::command]
fn tm_update_doc(path: String, tm_path_arg: String, store: State<TmStore>) -> Result<usize, String> {
    let doc = read_sdlxliff(&path).map_err(|e| e.to_string())?;
    let mut map = store.0.lock().map_err(|e| e.to_string())?;
    let key = crate::tm_path(&tm_path_arg)
        .canonicalize()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| tm_path_arg.clone());
    let tm = map
        .entry(key.clone())
        .or_insert_with(|| TranslationMemory::open(&key).expect("failed to open TM"));
    let mut prev: Option<String> = None;
    let mut added = 0usize;
    for (_unit, seg) in doc.iter_segments() {
        let src = cat_formats::elements_to_display(&seg.source.elements);
        if let Some(t) = &seg.target {
            let tgt = cat_formats::elements_to_display(&t.elements);
            if !tgt.trim().is_empty() && !src.trim().is_empty() {
                tm.add_pair_with_context(&src, &tgt, prev.as_deref())
                    .map_err(|e| e.to_string())?;
                added += 1;
            }
        }
        prev = Some(src);
    }
    Ok(added)
}

#[tauri::command]
fn qa_pair(src: String, tgt: String) -> Vec<(String, String)> {
    cat_qa::check_pair(&src, &tgt)
}

#[tauri::command]
fn tbx_load(path: String) -> Result<Vec<cat_formats::TermEntry>, String> {
    cat_formats::read_tbx(&path).map_err(|e| e.to_string())
}

#[tauri::command]
fn mt_translate(
    endpoint: String,
    api_key: String,
    model: String,
    target_language: String,
    text: String,
    terms: Option<Vec<(String, String)>>,
    context_before: Option<String>,
    context_after: Option<String>,
) -> Result<String, String> {
    let provider = cat_mt::OpenAiCompatible {
        endpoint,
        api_key,
        model,
        target_language,
    };
    provider
        .translate_full(
            &text,
            &terms.unwrap_or_default(),
            &context_before.unwrap_or_default(),
            &context_after.unwrap_or_default(),
        )
        .map_err(|e| e.to_string())
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            // file associations: "cat-app.exe" "D://file.sdlxliff"
            let args: Vec<String> = std::env::args().skip(1).collect();
            if let Some(file) = args.iter().find(|a| {
                let l = a.to_lowercase();
                l.ends_with(".sdlxliff") || l.ends_with(".xlf") || l.ends_with(".xliff") || l.ends_with(".mqxliff") || l.ends_with(".catdb") || l.ends_with(".sdlppx") || l.ends_with(".mqxlz")
            }) {
                use tauri::{Emitter, Manager};
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.emit("open-file-arg", file.clone());
                }
            }
            Ok(())
        })
        .manage(TmStore(Mutex::new(HashMap::new())))
        .invoke_handler(tauri::generate_handler![
            tm_open,
            tm_search,
            tm_import_sdltm,
            tm_import_tmx,
            tm_count,
            tm_concordance,
            read_bilingual,
            write_bilingual,
            doc_qa,
            tbx_load,
            mt_translate,
            pretranslate,
            pick_file,
            read_text_file,
            write_full,
            tm_cm_match,
            tm_search_multi,
            tm_add_pair,
            tm_update_doc,
            qa_pair,
            download_dictionary,
            detect_libreoffice_dicts,
            app_data_dir,
            pkg_import,
            pkg_export_return,
            deepl_translate,
            google_translate,
            ms_translate,
            save_text_file,
            tm_list,
            tm_edit,
            tm_delete,
            tm_dedupe,
            tm_export_tmx,
            pretranslate_folder,
            align_texts,
            tm_add_aligned,
            read_source_sentences
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
