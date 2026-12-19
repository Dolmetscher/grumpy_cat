//! cattool — CLI for the CAT engine.
//!
//! Commands:
//!   info <sdltm>                          — inspect a native Trados TM
//!   import-sdltm <in.sdltm> <out.db>      — import native Trados TM
//!   import-tmx <in.tmx> <out.db>          — import TMX
//!   export-tmx <db> <out.tmx>             — export our TM to TMX
//!   read-sdlxliff <file.sdlxliff>         — bilingual file stats + preview
//!   search <db> <query>                   — exact + fuzzy TM lookup

use anyhow::{bail, Result};
use cat_formats::{read_sdlxliff, read_tmx, doc_to_tus, write_tmx};
use cat_sdltm::SdlTmReader;
use cat_tm::TranslationMemory;
use std::path::PathBuf;

fn main() -> Result<()> {
    // Unix: make `cattool ... | head` exit quietly instead of panicking
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else {
        print_usage();
        std::process::exit(2);
    };
    match cmd.as_str() {
        "info" => cmd_info(&args[1..]),
        "import-sdltm" => cmd_import_sdltm(&args[1..]),
        "import-tmx" => cmd_import_tmx(&args[1..]),
        "export-tmx" => cmd_export_tmx(&args[1..]),
        "read-sdlxliff" => cmd_read_sdlxliff(&args[1..]),
        "read-po" => cmd_read_doc(&args[1..], |p| cat_formats::read_po(p)),
        "read-md" => cmd_read_doc(&args[1..], |p| cat_formats::read_markdown(p)),
        "read-docx" => cmd_read_doc(&args[1..], |p| cat_formats::read_docx(p)),
        "read-tbx" => cmd_read_tbx(&args[1..]),
        "qa-check" => cmd_qa_check(&args[1..]),
        "search" => cmd_search(&args[1..]),
        _ => {
            print_usage();
            bail!("unknown command: {}", cmd)
        }
    }
}

fn print_usage() {
    eprintln!(
        "cattool — CAT engine CLI\n\
         Commands:\n\
         \x20 info <in.sdltm>\n\
         \x20 import-sdltm <in.sdltm> <out.catdb>\n\
         \x20 import-tmx <in.tmx> <out.catdb>\n\
         \x20 export-tmx <db.catdb> <out.tmx>\n\
         \x20 read-sdlxliff <in.sdlxliff>\n\
         \x20 read-po <in.po>\n\
         \x20 read-md <in.md>\n\
         \x20 read-docx <in.docx> [--sentences]\n\
         \x20 read-tbx <in.tbx>\n\
         \x20 qa-check <in.sdlxliff>\n\
         \x20 search <db.catdb> <query>"
    );
}

fn cmd_info(args: &[String]) -> Result<()> {
    let Some(path) = args.first() else { bail!("need path") };
    let r = SdlTmReader::open(path)?;
    let info = r.info()?;
    println!(
        "TM \"{}\": {} -> {}, header TUs: {}",
        info.name, info.source_language, info.target_language, info.tu_count
    );
    let tus = r.read_tus()?;
    println!("Readable TUs: {}", tus.len());
    if let Some(first) = tus.first() {
        println!("First TU: {:?} -> {:?}", first.source.text(), first.target.text());
    }
    Ok(())
}

fn cmd_import_sdltm(args: &[String]) -> Result<()> {
    let (src, dst) = two_paths(args)?;
    let reader = SdlTmReader::open(&src)?;
    let info = reader.info()?;
    let tus = reader.read_tus()?;
    let tm = TranslationMemory::open(&dst)?;
    let n = tm.add_tus(&tus)?;
    tm.reindex()?;
    tm.set_meta("source_language", &info.source_language.0)?;
    tm.set_meta("target_language", &info.target_language.0)?;
    tm.set_meta("tm_name", &info.name)?;
    println!(
        "Imported {} TUs from \"{}\" ({} -> {}) into {}",
        n,
        info.name,
        info.source_language,
        info.target_language,
        dst.display()
    );
    Ok(())
}

fn cmd_import_tmx(args: &[String]) -> Result<()> {
    let (src, dst) = two_paths(args)?;
    let doc = read_tmx(&src)?;
    let tus = doc_to_tus(&doc);
    let tm = TranslationMemory::open(&dst)?;
    let n = tm.add_tus(&tus)?;
    tm.reindex()?;
    tm.set_meta("source_language", &doc.source_lang)?;
    tm.set_meta("target_language", &doc.target_lang)?;
    println!(
        "Imported {} TUs ({} -> {}) from {} into {}",
        n, doc.source_lang, doc.target_lang, src.display(), dst.display()
    );
    Ok(())
}

fn cmd_export_tmx(args: &[String]) -> Result<()> {
    let (src, dst) = two_paths(args)?;
    let tm = TranslationMemory::open_readonly(&src)?;
    let tus = tm.iter_tus()?;
    let mut doc = tus_to_doc(&tus);
    if let Some(src_lang) = tm.get_meta("source_language")? {
        doc.source_lang = src_lang;
    }
    if let Some(trg_lang) = tm.get_meta("target_language")? {
        doc.target_lang = trg_lang;
    }
    write_tmx(&doc, &dst)?;
    println!(
        "Exported {} TUs ({} -> {}) to {}",
        tus.len(), doc.source_lang, doc.target_lang, dst.display()
    );
    Ok(())
}

fn cmd_read_sdlxliff(args: &[String]) -> Result<()> {
    let Some(path) = args.first() else { bail!("need path") };
    let doc = read_sdlxliff(path)?;
    println!(
        "{}: {} -> {}, {} trans-units, {} segments",
        path,
        doc.source_lang,
        doc.target_lang,
        doc.units.len(),
        doc.segment_count()
    );
    if let Some(o) = &doc.original {
        println!("Original: {}", o);
    }
    println!("\nFirst 5 segments:");
    for (i, (_, seg)) in doc.iter_segments().enumerate().take(5) {
        println!(
            "  [{}] status={:?}  {:?} -> {:?}",
            seg.id,
            seg.status,
            cat_formats::elements_to_display(&seg.source.elements),
            seg.target
                .as_ref()
                .map(|t| cat_formats::elements_to_display(&t.elements))
        );
        let _ = i;
    }
    Ok(())
}

fn cmd_read_doc(
    args: &[String],
    reader: fn(&std::path::Path) -> std::io::Result<cat_formats::BilingualDoc>,
) -> Result<()> {
    let sentences = args.iter().any(|a| a == "--sentences");
    let Some(path) = args.iter().find(|a| !a.starts_with("--")) else { bail!("need path") };
    let mut doc = reader(std::path::Path::new(path))?;
    if sentences {
        doc = doc.split_into_sentences();
    }
    println!(
        "{}: {} units, {} segments",
        path,
        doc.units.len(),
        doc.segment_count()
    );
    println!("\nFirst 5 units:");
    for (u, seg) in doc.iter_segments().take(5) {
        println!(
            "  [{}] {:?} -> {:?}",
            u.id,
            cat_formats::elements_to_display(&seg.source.elements),
            seg.target
                .as_ref()
                .map(|t| cat_formats::elements_to_display(&t.elements))
        );
    }
    Ok(())
}

fn cmd_read_tbx(args: &[String]) -> Result<()> {
    let Some(path) = args.first() else { bail!("need path") };
    let terms = cat_formats::read_tbx(path)?;
    println!("{}: {} term pairs", path, terms.len());
    for t in terms.iter().take(15) {
        println!("  {} [{}->{}] = {}", t.source, t.source_lang, t.target_lang, t.target);
    }
    Ok(())
}

fn cmd_qa_check(args: &[String]) -> Result<()> {
    let Some(path) = args.first() else { bail!("need path") };
    let doc = read_sdlxliff(path)?;
    let issues = cat_qa::check_doc(&doc);
    let errors = issues.iter().filter(|i| i.severity == cat_qa::Severity::Error).count();
    println!(
        "{}: {} segments, {} QA issues ({} errors, {} warnings)",
        path,
        doc.segment_count(),
        issues.len(),
        errors,
        issues.len() - errors
    );
    for i in issues.iter().take(30) {
        println!(
            "  [{}] seg {}: {} — {}",
            match i.severity { cat_qa::Severity::Error => "E", _ => "W" },
            i.seg_id,
            i.code,
            i.message
        );
    }
    if issues.len() > 30 {
        println!("  ... and {} more", issues.len() - 30);
    }
    Ok(())
}

fn cmd_search(args: &[String]) -> Result<()> {
    let (db, query) = match args {
        [a, b] => (PathBuf::from(a), b.clone()),
        _ => bail!("need db and query"),
    };
    let mut tm = TranslationMemory::open_readonly(&db)?;
    tm.load_index()?;

    println!("Exact:");
    let exact = tm.exact_match(&query)?;
    if exact.is_empty() {
        println!("  (none)");
    }
    for m in exact.iter().take(3) {
        println!("  100%  -> {:?}", m.target_text);
    }

    println!("\nFuzzy:");
    let matches = tm.fuzzy_search(&query, 30.0, 5)?;
    if matches.is_empty() {
        println!("  (none)");
    }
    for m in &matches {
        println!(
            "  {:5.1}%  {:?}  ->  {:?}  {:?}",
            m.score,
            truncate(&m.source_text, 50),
            truncate(&m.target_text, 50),
            m.penalties
        );
    }
    Ok(())
}

fn tus_to_doc(tus: &[cat_tm::StoredTu]) -> cat_formats::BilingualDoc {
    use cat_core::Segment;
    let mut doc = cat_formats::BilingualDoc {
        format: "sdlxliff".into(),
        source_lang: "en".into(),
        target_lang: "xx".into(),
        original: None,
        units: Vec::new(),
    };
    for tu in tus {
        doc.units.push(cat_formats::TransUnit {
            id: format!("tu-{}", tu.id),
            para_source: tu.source_text.clone(),
            segments: vec![cat_formats::BiSegment {
                id: "1".into(),
                source: Segment::from_text(tu.source_text.clone()),
                target: Some(Segment::from_text(tu.target_text.clone())),
                status: None,
                comment: None,
            }],
        });
    }
    doc
}

fn two_paths(args: &[String]) -> Result<(PathBuf, PathBuf)> {
    match args {
        [a, b] => Ok((PathBuf::from(a), PathBuf::from(b))),
        _ => bail!("need two paths"),
    }
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}
