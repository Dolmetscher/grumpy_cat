//! sdlinfo — inspect a native Trados .sdltm: metadata + segment preview.
//!
//! Usage: sdlinfo <path-to.sdltm> [query string]

use anyhow::Result;
use cat_tm::TranslationMemory;
use std::path::PathBuf;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("Usage: sdlinfo <path-to.sdltm> [query]");
        std::process::exit(2);
    }
    let path = PathBuf::from(&args[1]);
    let query = args.get(2).map(|s| s.as_str());

    let reader = cat_sdltm::SdlTmReader::open(&path)?;
    let info = reader.info()?;
    println!("TM: {} ({} -> {})", info.name, info.source_language, info.target_language);

    let tus = reader.read_tus()?;
    println!("TUs read: {} (header says {})", tus.len(), info.tu_count);

    // import into our own engine and demo search
    let mut tm = TranslationMemory::in_memory()?;
    tm.add_tus(&tus)?;
    tm.reindex()?;
    tm.load_index()?;
    println!("Our engine: {} TUs indexed", tm.tu_count()?);

    if let Some(q) = query {
        println!("\nExact matches for {:?}:", q);
        for m in tm.exact_match(q)?.into_iter().take(3) {
            println!("  100%  -> {}", m.target_text);
        }
        println!("\nFuzzy matches:");
        for m in tm.fuzzy_search(q, 30.0, 5)? {
            println!(
                "  {:5.1}%  src: {}  ->  {}",
                m.score,
                truncate(&m.source_text, 60),
                truncate(&m.target_text, 60)
            );
        }
    }

    Ok(())
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let cut: String = s.chars().take(n).collect();
        format!("{}…", cut)
    }
}
