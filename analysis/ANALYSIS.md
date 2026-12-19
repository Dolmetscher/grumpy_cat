# Trados Studio 15 (2019) — Reverse-Engineering Findings

Studied: `C:\Program Files (x86)\SDL\SDL Trados Studio\Studio15` (480 files)
Real user data studied: `C:\Users\dolme\Documents\Studio 2022\` (projects + TM)
Date: 2026-12-18

## 1. Product architecture (confirmed from shipped assemblies)

Trados Studio 2019 is a **32-bit WPF .NET Framework** application (`SDLTradosStudio.exe`).
Layered architecture, each layer independently reusable as a design spec:

| Layer | Assemblies | Role |
|---|---|---|
| TM engine | `Sdl.LanguagePlatform.TranslationMemory*.dll`, `Sdl.LanguagePlatform.Core.dll`, `.Lingua`, `.IO`, `.Stat`, `.NLP.resources` | Tokenization, fuzzy matching, alignment models (word-level), penalties, concordance |
| File-type framework | `Sdl.FileTypeSupport.Framework.*`, `Sdl.FileTypeSupport.Filters.*` (40+ filters: Word, Excel, PowerPoint, IDML, HTML, XML, PO, JSON, SRT, MD via Markdig) | Source parsing → bilingual content model |
| Bilingual content model (BCM) | `Sdl.Core.Bcm.BcmModel.dll`, `BcmConverters.dll` | Segment model: paragraphs → segments → tag pairs + placeholders |
| Project API | `Sdl.ProjectApi.*` (~20 dlls), automatic tasks (Analysis, PerfectMatch, PreTranslate, UpdateTM, WordCount...) | Project model, task pipeline |
| UI | WPF + Infragistics WinForms/WPF suite, MVVM Light | Editor, TM/term windows |
| Licensing | Sentinel RMS (SafeNet), `Sdl.Common.Licensing.*` | Proprietary DRM (32-bit SentinelRMSCore32.dll) |
| Misc | Hunspell (spellcheck), ICU 55 (`icu*.dll`), Snowball stemmers, AnTLR, System.Data.SQLite, Xerces-C, SolidFramework (PDF) | |

Other confirms:
- `System.Data.SQLite.dll` ships with Studio → **.sdltm is plain SQLite**.
- `Trados.Interop.TMAccess.dll` → legacy `.sdltb` = Microsoft Access/JET COM interop.
- `Xliff.OM.dll` → XLIFF 2.0 object model present.
- SDK folder only contains **MultiTerm** SDK, no Studio SDK here (Studio SDK is a separate download).
- XML API docs shipped: `Sdl.LanguagePlatform.TranslationMemory.xml` (322 KB) and `Sdl.LanguagePlatform.Core.xml` (454 KB) — full public API doc of the matching engine.

## 2. `.sdltm` format (verified against real `en-ru_common.sdltm`, 1.2 MB, 565 TUs)

Plain SQLite DB. Tables:

- **translation_memories** — name, `source_language`/`target_language` (BCP-47, e.g. `en-US`/`ru-RU`), tucount, `fuzzy_indexes` bitmask, `fga_support` (fine-grained alignment), `text_context_match_type`.
- **translation_units** — the workhorse:
  - `source_segment` / `target_segment` **TEXT**: XML-serialized segment:
    `<Segment xmlns=...><Elements><Text><Value>INVOICE#BOMIG2024/57</Value></Text>...`
    (tags are `<TagPair>`/`<Tag>` elements, placeholders `<Placeholder>`)
  - `source_hash` / `target_hash` INTEGER — exact-match hash (e.g. `1509795867`)
  - `source_tags` / `target_tags` BLOB — tag structure serialization
  - `source_token_data` BLOB — tokenization cache (header `02 03 00 01`, then token records)
  - `alignment_data` BLOB — word-alignment model data
  - dates/users: creation, change, last_used, `usage_counter`
- **vocab_src / vocab_trg** — `id, vocab TEXT, freq INT`: tokenized vocabulary with frequency (empty in small TMs; built by recompute).
- **fuzzy_data** — `translation_unit_id, fi1, fi2, fi4, fi8 TEXT`: **fuzzy index = pipe-separated vocab IDs bucketed by word frequency** (fi1 = rarest words bucket, fi2/fi4/fi8 = progressively more common). This is the candidate-preselection index that makes fuzzy lookup fast. Values are signed 32-bit ints (e.g. `99652|62777665|||34442|99652|1185806741|1946107730`).
- **trans_model** — `sourcekey, targetkey, floatval`: lexical translation model (word→word probabilities, P(src|trg) alignment scoring).
- **translation_unit_contexts** — `left_source_context, left_target_context` hashes → context match (100% CM).
- **translation_unit_idcontexts** — string ID contexts.
- **translation_unit_fragments** — `fragment_hash` → fragment/subsegment matching.
- **attributes / string_attributes / numeric_attributes / date_attributes / picklist_*** — custom TM fields + filter expressions.

## 3. `.sdlxliff` format (verified against real project files)

XLIFF 1.2 + SDL namespace, no custom encryption:
```xml
<xliff xmlns:sdl="http://sdl.com/FileTypes/SdlXliff/1.0" xmlns="urn:oasis:names:tc:xliff:document:1.2" version="1.2" sdl:version="1.0">
  <file original="..." datatype="x-sdlfilterframework2" source-language="en-US" target-language="ru-RU">
    <header><reference><internal-file form="base64">…original file preview…</internal-file></reference>…</header>
    <body>
      <group>
        <sdl:cxts><sdl:cxt id="1"/>…<sdl:node id="1"/></sdl:cxts>
        <trans-unit id="guid">
          <source>…</source>
          <seg-source><mrk mtype="seg" mid="1">INVOICE#BOMIG2024/57</mrk></seg-source>
          <target><mrk mtype="seg" mid="1">СЧЕТ № BOMIG2024/57</mrk></target>
          <sdl:seg-defs><sdl:seg id="1" conf="Translated"/></sdl:seg-defs>
        </trans-unit>
      </group>…
```
- Segmentation = `<mrk mtype="seg" mid=N>` pairs; segment status in `sdl:seg-defs/@conf` (NotTranslated/Draft/Translated/ReviewAccepted/...).
- Inline tags = standard XLIFF `<bpt>/<ept>/<ph>` inside `mrk`.
- SDL project files use **UTF-8 with BOM**.
- The TM content matched project content exactly (import path project→TM confirmed).

## 4. `.sdlproj` (project manifest)

XML: language directions with SettingsBundles, TM/termbase cascade (`CascadeItem`, `AutoSuggestDictionaries`), file-type config per file, AnalysisStatistics (Total/Repetitions/Perfect/InContextExact/Exact/Fuzzy/New buckets), ConfirmationStatistics.

## 5. Matching engine API (from shipped XML docs)

Key documented classes: `AppliedPenalty(PenaltyType, Int32)` — the Trados scoring model applies **penalties** (not just similarity %): TM field mismatch, multiple translations, tag mismatch, formatting, non-word chars, partial/fuzzy bucket, etc. `FilterExpression` (Atomic/Composed over field values), `TranslationUnit`, `DuplicateIterator`, `EditScripts` (bulk TU transformations), `Segment` with tag pair model in `Sdl.LanguagePlatform.Core`.

## 6. Conclusions for our CAT ("Trados killer")

1. **.sdltm read/compat is trivial** for a Rust engine: rusqlite can open, read, and import TUs from real Trados TMs day one (schema fully mapped above).
2. **Fuzzy index design replicated**: vocab table (token→id, freq) + frequency-bucketed per-TU token lists is exactly what Trados does; we can do better with Rust: dense u32 vocab IDs, arena of token lists, rayon parallel scoring.
3. **.sdlxliff is a plain XML profile** — readable/writable without touching proprietary code. Supporting `mrk mtype="seg"` + `sdl:seg-defs` gives full interop with Studio projects.
4. The scoring model must be **penalty-based** to feel like Trados; similarity % alone is not enough (exact 100% = 100 − penalties).
5. Weak points to exploit: 32-bit memory limits (4 GB), Windows-only, slow SQLite lookups (their fuzzy index is text-parsed on every lookup — we'll preparse on load).

## 7. Project layout (this repo, on D:)

```
D:\cat-rust\
├── analysis/            ← REA findings + TM samples (this dir)
│   ├── samples/*.sdltm  (copies of user's real TMs for testing, read-only)
├── engine/              ← Rust workspace
│   ├── crates/
│   │   ├── cat-core     ← segment model, tags, tokenization, language codes
│   │   ├── cat-tm       ← TM store (SQLite), vocab index, fuzzy search
│   │   └── cat-sdltm    ← read/import native Trados .sdltm files
│   └── Cargo.toml
└── app/                 ← Tauri shell (UI: virtualized segment grid editor) — phase 2
```

Roadmap:
1. ✅ REA analysis (this doc)
2. cat-core + cat-sdltm import + fuzzy search CLI demo on real TM
3. TMX/TBX import-export, sdlxliff writer
4. Tauri app: segment grid (virtual scrolling), TM matches panel, concordance
5. QA checks, filters (DOCX/PO/MD), MT plug points
