// Grumpy CAT — front-end logic (vanilla JS, uses withGlobalTauri)
// Lazy resolve: survives late Tauri injection and plain-browser preview
const invoke = (...args) => {
  const t = window.__TAURI__;
  if (t && t.core && t.core.invoke) return t.core.invoke(...args);
  if (t && t.invoke) return t.invoke(...args);
  return Promise.reject("Tauri API недоступен (запуск вне приложения?)");
};

const ROW_H = 44;
const OVERSCAN = 10;

let segments = [];   // [{unitId, segId, source, target, status, comment}]
let selected = -1;
let tmPath = "";
let dirty = false;
let pkgState = null; // {pkgPath, projectDir}
function markDirty() {
  if (dirty) return;
  dirty = true;
  const d = $("docInfo");
  if (d && !d.dataset.savedTail) d.dataset.savedTail = d.textContent;
}
function clearDirty() {
  dirty = false;
  const d = $("docInfo");
  if (d && d.dataset.savedTail) { d.textContent = d.dataset.savedTail; delete d.dataset.savedTail; }
}

const $ = (id) => document.getElementById(id);

// ---- virtualized grid ----
const viewport = $("gridViewport");
const rowsEl = $("gridRows");
const spacer = $("gridSpacer");

function visibleIndices() {
  return FILTER.show.size ? [...FILTER.show] : segments.map((_, i) => i);
}
function renderWindow() {
  const vis = visibleIndices();
  const scrollTop = viewport.scrollTop;
  const height = viewport.clientHeight;
  const firstPos = Math.max(0, Math.floor(scrollTop / ROW_H) - OVERSCAN);
  const lastPos = Math.min(vis.length, Math.ceil((scrollTop + height) / ROW_H) + OVERSCAN);

  spacer.style.height = vis.length * ROW_H + "px";
  rowsEl.style.transform = `translateY(${firstPos * ROW_H}px)`;

  let html = "";
  for (let pos = firstPos; pos < lastPos; pos++) {
    const i = vis[pos];
    const s = segments[i];
    const status = s.status || "";
    html += `
      <div class="row ${i === selected ? "selected" : ""}" data-i="${i}" style="height:${ROW_H}px">
        <span class="num">${i + 1}</span>
        <span class="src" title="${esc(s.source)}">${renderSrcRich(s.source)}</span>
        <span class="trg" title="${esc(s.target || "")}">${renderRich(s.target || "")}</span>
        <span class="status ${status}">${s.comment ? '<span class="comment-dot" title="' + esc(s.comment) + '"></span>' : ""}${esc(displayStatus(status) || "")}</span>
      </div>`;
  }
  rowsEl.innerHTML = html;
  updateProgress();
}
function updateProgress() {
  if (!segments.length) { $("progressFill").style.width = "0%"; $("progressPct").textContent = ""; return; }
  const confirmed = segments.filter((s) => ["Translated", "ApprovedTranslation", "ApprovedSignOff"].includes(s.status || "")).length;
  const pct = Math.round((confirmed / segments.length) * 100);
  $("progressFill").style.width = pct + "%";
  $("progressPct").textContent = pct + "%";
}

viewport.addEventListener("scroll", () => requestAnimationFrame(renderWindow));
viewport.addEventListener("click", (e) => {
  const row = e.target.closest(".row");
  if (!row) return;
  selected = parseInt(row.dataset.i, 10);
  renderWindow();
  fillEditor(segments[selected]);
  showMatchPanel(segments[selected]);
});

// ---- grid filters ----
const FILTER = { statuses: new Set(), text: "", untranslatedOnly: false, minTm: 0, show: new Set() };
$("filterToggle").addEventListener("click", () => $("filterBar").classList.toggle("hidden"));
function applyFilters() {
  FILTER.statuses = new Set(
    [...$("filterStatuses").selectedOptions].map((o) => o.value)
  );
  FILTER.text = $("filterText").value.trim().toLowerCase();
  FILTER.untranslatedOnly = $("filterUntranslated").checked;
  FILTER.minTm = parseInt($("filterTmMin").value || "0", 10);
  FILTER.show = new Set(
    segments.map((s, i) => i).filter((i) => {
      const seg = segments[i];
      if (FILTER.untranslatedOnly && seg.target) return false;
      if (FILTER.statuses.size) {
        const st = seg.status || "";
        if (!FILTER.statuses.has(st)) return false;
      }
      if (FILTER.text &&
          !seg.source.toLowerCase().includes(FILTER.text) &&
          !(seg.target || "").toLowerCase().includes(FILTER.text)) return false;
      if (FILTER.minTm > 0) {
        const sc = tmScores[i];
        if (sc === undefined || sc < FILTER.minTm) return false;
      }
      return true;
    })
  );
  updateFilterCount();
  renderWindow();
}
let tmScores = []; // best TM score per segment index (cached)
function updateFilterCount() {
  const n = FILTER.show.size;
  $("filterCount").textContent =
    n === segments.length ? "" : `показано ${n} из ${segments.length}`;
}
["filterStatuses", "filterText", "filterUntranslated", "filterTmMin"].forEach((id) => {
  $(id).addEventListener("change", applyFilters);
  if (id === "filterText") $(id).addEventListener("input", applyFilters);
});
$("filterReset").addEventListener("click", () => {
  $("filterStatuses").selectedIndex = -1;
  $("filterText").value = "";
  $("filterUntranslated").checked = false;
  $("filterTmMin").value = 0;
  applyFilters();
});

// Render text with {tag} markers as visual chips (WYSIWYG-ish)
function renderRich(text) {
  const escaped = esc(text);
  return escaped.replace(/\{[^{}]*\}/g, (m) => `<span class="tagchip" title="${esc(m)}">${esc(m)}</span>`);
}
// source variant: chips + term highlighting
function renderSrcRich(text) {
  let out = renderRich(text);
  if (terms.length) {
    for (const t of terms) {
      const re = new RegExp(escapeRe(esc(t.source)), "gi");
      out = out.replace(re, (m) => `<span class="term-hit">${m}</span>`);
    }
  }
  return out;
}

const STATUS_RU = {
  "Draft": "Черновик",
  "Translated": "Переведено",
  "ApprovedTranslation": "Перевод утверждён",
  "RejectedTranslation": "Отклонён перевод",
  "ApprovedSignOff": "Утверждён",
  "RejectedSignOff": "Отклонена подпись",
};
function displayStatus(st) {
  return st ? (STATUS_RU[st] || st) : "Не переведён";
}

function esc(s) {
  return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/"/g, "&quot;");
}

// ---- TM panel ----
function showMatchPanel(seg) {
  $("matchSource").textContent = seg?.source || "";
  $("matchList").innerHTML = "";
  if (seg && SETTINGS.autoSearch) doSearch();
  if (typeof renderTerms === "function") renderTerms();
}

// ---- segment editor ----
function fillEditor(seg) {
  $("edSource").innerHTML = highlightTerms(seg?.source || "");
  $("edComment").value = seg?.comment || "";
  $("edTarget").value = seg?.target || "";
  $("edStatus").value = seg?.status || "";
  $("edInfo").textContent = selected >= 0 ? `сегмент ${selected + 1} из ${segments.length}` : "";
}

function applyEditor(statusOverride) {
  if (selected < 0) return;
  const t = $("edTarget").value;
  const seg = segments[selected];
  const confirmedStatus = ["Translated", "ApprovedTranslation", "ApprovedSignOff"];
  if (reviewMode && confirmedStatus.includes(seg.status || "") && t.trim() && t !== seg.target) {
    const stamp = new Date().toISOString().slice(0, 16).replace("T", " ");
    const audit = `ревью ${stamp}: «${(seg.target || "(пусто)").slice(0, 80)}» → «${t.trim().slice(0, 80)}»`;
    seg.comment = (seg.comment ? seg.comment + " | " : "") + audit;
  }
  segments[selected].target = t.trim() ? t : null;
  segments[selected].comment = $("edComment").value.trim() || seg.comment;
  segments[selected].status = statusOverride !== undefined
    ? statusOverride
    : ($("edStatus").value || null);
  const n = propagateTranslation(selected);
  markDirty();
  renderWindow();
  fillEditor(segments[selected]);
  $("edInfo").textContent = "применено" + (n ? `, распространено на ${n} одинаковых сегментов` : "");
}
function jumpToNext(untranslatedOnly) {
  const vis = visibleIndices();
  const pos = vis.indexOf(selected);
  for (let k = pos + 1; k < vis.length; k++) {
    const i = vis[k];
    if (!untranslatedOnly || !segments[i].target) {
      selected = i;
      // keep the row in view
      const rowTop = k * ROW_H;
      if (rowTop < viewport.scrollTop || rowTop + ROW_H > viewport.scrollTop + viewport.clientHeight) {
        viewport.scrollTop = Math.max(0, rowTop - ROW_H * 2);
      }
      renderWindow();
      fillEditor(segments[selected]);
      showMatchPanel(segments[selected]);
      $("edTarget").focus();
      return;
    }
  }
  $("edInfo").textContent = untranslatedOnly ? "непереведённых сегментов больше нет" : "документ закончился";
}
async function confirmAndNext(status) {
  const lim = SETTINGS.maxLen || 0;
  if (lim && $("edTarget").value.length > lim && !confirm(`Перевод длиннее лимита (${lim} симв.). Подтвердить?`)) return;
  if (!(await qaBeforeConfirm())) return;
  applyEditor(status ?? "Translated");
  jumpToNext(status === undefined); // untranslated-only for plain Ctrl+Enter
}
$("edApply").addEventListener("click", () => applyEditor());

// ---- автопропускание: same source → same translation ----
function propagateTranslation(idx) {
  if (!SETTINGS.propagate) return 0;
  const src = segments[idx].source;
  if (!segments[idx].target) return 0;
  const min = SETTINGS.propMin || 100;
  const srcWords = src.split(/\s+/).filter(Boolean);
  function similarity(a, b) {
    if (a === b) return 100;
    const bw = b.split(/\s+/).filter(Boolean);
    // bag-of-words overlap (fast, no full Levenshtein for long texts)
    const setA = new Map();
    for (const w of srcWords) setA.set(w.toLowerCase(), (setA.get(w.toLowerCase()) || 0) + 1);
    let hit = 0;
    for (const w of bw) {
      const lw = w.toLowerCase();
      const c = setA.get(lw) || 0;
      if (c > 0) { hit++; setA.set(lw, c - 1); }
    }
    return Math.round((2 * hit * 100) / (srcWords.length + bw.length));
  }
  let n = 0;
  for (let i = 0; i < segments.length; i++) {
    if (i === idx) continue;
    if (segments[i].target) continue;
    const sim = min >= 100 ? (segments[i].source === src ? 100 : 0) : similarity(src, segments[i].source);
    if (sim >= min) {
      segments[i].target = segments[idx].target;
      if (SETTINGS.propConfirm) segments[i].status = "Translated";
      if (min < 100 && sim < 100) {
        segments[i].comment = (segments[i].comment ? segments[i].comment + " | " : "") +
          `распространено из сегмента ${idx + 1} (сходство ${sim}%)`;
      }
      n++;
    }
  }
  if (n) renderWindow();
  return n;
}

$("edCopySrc").addEventListener("click", () => {
  if (selected < 0) return;
  $("edTarget").value = segments[selected].source;
});

$("edClear").addEventListener("click", () => {
  if (selected < 0) return;
  $("edTarget").value = "";
});

$("edStatus").addEventListener("change", () => {
  if (selected < 0) return;
  segments[selected].status = $("edStatus").value || null;
  markDirty();
  renderWindow();
});

function tmPaths() {
  const extra = (SETTINGS.tmExtra || "").split(/\r?\n/).map((x) => x.trim()).filter(Boolean);
  return tmPath ? [tmPath, ...extra.filter((x) => x !== tmPath)] : extra;
}
async function doSearch() {
  const seg = segments[selected];
  const paths = tmPaths();
  if (!seg || !paths.length) return;
  const min = parseInt($("matchThreshold").value || "50", 10);
  // CM first: exact source + same previous segment
  let cm = null;
  try {
    cm = await invoke("tm_cm_match", {
      path: paths[0],
      source: seg.source,
      prevSource: selected > 0 ? segments[selected - 1].source : "",
    });
  } catch (e) {}
  const res = paths.length === 1
    ? await invoke("tm_search", { path: paths[0], query: seg.source, minScore: min, limit: 5 })
    : await invoke("tm_search_multi", { paths, query: seg.source, minScore: min, limit: 5 });
  if (cm) res.unshift({ ...cm, score: 102, penalties: [["context match", 0]] });
  // automation: CM and exact matches substitute into an empty target
  if (SETTINGS.autoFill && res.length && res[0].score >= 100 && !seg.target) {
    seg.target = res[0].target_text;
    if (SETTINGS.autoStatus) seg.status = "Translated";
    fillEditor(seg);
    renderWindow();
  }
  const list = $("matchList");
  list.innerHTML = "";
  for (const m of res) {
    const div = document.createElement("div");
    div.className = "match";
    const score = Math.round(m.score);
    const cmBadge = score > 100 ? '<span class="cm-badge">CM</span>' : "";
    div.innerHTML = `
      ${cmBadge}<span class="score ${score >= 100 ? "exact" : ""}">${score}%</span>
      ${m.penalties.length ? `<small>${esc(m.penalties.map((p) => p[0]).join(", "))}</small>` : ""}
      <div class="src">${esc(m.source_text)}</div>
      <div class="trg">${esc(m.target_text)}</div>`;
    div.addEventListener("click", () => {
      segments[selected].target = m.target_text;
      const n = propagateTranslation(selected);
      markDirty();
      fillEditor(segments[selected]);
      renderWindow();
      if (n) $("edInfo").textContent = `распространено на ${n} одинаковых сегментов`;
    });
    list.appendChild(div);
  }
  if (!res.length) list.innerHTML = "<em>Нет совпадений</em>";
}
$("btnSearchTm").addEventListener("click", doSearch);

// ---- toolbar actions ----
$("btnBrowseTbx").addEventListener("click", async () => {
  const p = await invoke("pick_file", {
    filterName: "Глоссарий (.tbx)",
    extensions: ["tbx"],
  });
  if (!p) return;
  $("tbxPath").value = p;
  $("btnLoadTbx").click();
});

async function openTm(path) {
  if (!path) return;
  try {
    const info = await invoke("tm_open", { path });
    tmPath = path;
    SETTINGS.tmPrimary = path;
    saveSettings();
    $("tmInfo").textContent = `ТМ: ${info.tu_count} ТУ`;
  } catch (e) {
    alert("Не удалось открыть ТМ:\n" + e);
  }
}
async function openTmDialog() {
  const p = await invoke("pick_file", {
    filterName: "Память перевода (.catdb)",
    extensions: ["catdb"],
  });
  if (p) openTm(p);
}
// single-time binding: reopen the last TM on start if it still exists

async function importSdltm() {
  const src = prompt("Путь к .sdltm:", "D:////cat-rust////analysis////samples////en-ru_common.sdltm");
  if (!src) return;
  const dst = prompt("Путь к нашей ТМ (.catdb):", "D:////cat-rust////data////en-ru.catdb");
  if (!dst) return;
  const msg = await invoke("tm_import_sdltm", { src, dst });
  await openTm(dst);
  alert(msg);
}

async function importTmx() {
  const src = prompt("Путь к TMX:");
  if (!src) return;
  const dst = prompt("Путь к нашей ТМ (.catdb):", "D:////cat-rust////data////imported.catdb");
  if (!dst) return;
  const msg = await invoke("tm_import_tmx", { src, dst });
  await openTm(dst);
  alert(msg);
}

// ---- settings (Параметры) ----
const SETTINGS = {
  mtEndpoint: "", mtKey: "", mtModel: "",
  autoSearch: true, autoFill: false, autoStatus: false,
  spellCheck: false, skipUpper: true, skipUrls: true, skipDigits: true, dictPath: "",
  propagate: false, propMin: 100, propConfirm: true,
  qaConfirm: false, tmExtra: "", theme: "dark",
  pretransMin: 70, tmPrimary: "",
  mtProvider: "openai", msRegion: "",
  qaTags: true, qaNumbers: true, qaPunct: true, qaLiteral: false, qaRealtime: false,
  maxLen: 0,
};
let userWords = [];
try { userWords = JSON.parse(localStorage.getItem("catrust-userwords") || "[]"); } catch (e) {}
try { Object.assign(SETTINGS, JSON.parse(localStorage.getItem("catrust-settings") || "{}")); } catch (e) {}
function saveSettings() {
  localStorage.setItem("catrust-settings", JSON.stringify(SETTINGS));
}

// single-time binding: reopen the last TM on start if it still exists
(async () => {
  const saved = SETTINGS.tmPrimary;
  if (saved) {
    try {
      const info = await invoke("tm_open", { path: saved });
      tmPath = saved;
      $("tmInfo").textContent = `ТМ: ${info.tu_count} ТУ`;
    } catch (e) {}
  }
})();

$("btnBrowseDoc").addEventListener("click", async () => {
  const p = await invoke("pick_file", {
    filterName: "Двуязычные документы (.sdlxliff)",
    extensions: ["sdlxliff"],
  });
  if (!p) return;
  $("docPath").value = p;
  $("btnOpenDoc").click();
});

$("btnOpenDoc").addEventListener("click", async () => {
  const path = $("docPath").value.trim();
  if (!path) {
    alert("Укажите путь к документу или нажмите «…» для выбора файла");
    return;
  }
  if (dirty && !confirm("В документе есть несохранённые правки. Открыть новый и потерять их?")) return;
  try {
    const doc = await invoke("read_bilingual", {
      path,
      sentences: $("sentencesCb").checked,
    });
    segments = doc.segments.map((x) => ({ ...x, comment: x.comment || null }));
    selected = -1;
    clearDirty();
    renderWindow();
    $("docInfo").textContent = `${segments.length} сегментов · ${doc.source_lang} → ${doc.target_lang}`;
    document.querySelector("#gridHeader .src").textContent = `${doc.source_lang} → ${doc.target_lang}`;
  } catch (e) {
    alert("Не удалось открыть документ:\n" + e);
  }
});

// ---- save document ----
$("btnSaveDoc").addEventListener("click", async () => {
  if (!segments.length) {
    alert("Документ не открыт");
    return;
  }
  const orig = $("docPath").value.trim();
  const savePath = prompt(
    "Куда сохранить? (рекомендуется копия, оригинал не трогаем)",
    orig.replace(/\.sdlxliff$/i, "") + "-catrust.sdlxliff"
  );
  if (!savePath) return;
  const out = await invoke("write_full", {
    path: savePath,
    segments: segments.map((s) => ({
      source: s.source,
      target: s.target,
      status: s.status,
      comment: s.comment,
    })),
  });
  clearDirty();
  $("docInfo").textContent = "Сохранено: " + out;
  alert("Документ сохранён:\n" + out);
});

// ---- add to TM / update TM from document ----
$("edAddTm").addEventListener("click", async () => {
  if (selected < 0 || !segments[selected].target || !tmPath) {
    alert("Нужны: выбранный переведённый сегмент и открытая ТМ");
    return;
  }
  const prev = selected > 0 ? segments[selected - 1].source : null;
  const id = await invoke("tm_add_pair", {
    path: tmPath,
    source: segments[selected].source,
    target: segments[selected].target,
    prevSource: prev,
  });
  $("edInfo").textContent = `добавлено в ТМ (id ${id}, контекст учтён для CM)`;
});

async function updateTm() {
  if (!segments.length || !tmPath) {
    alert("Нужны открытые документ и ТМ");
    return;
  }
  const n = await invoke("tm_update_doc", { path: $("docPath").value.trim(), tmPathArg: tmPath });
  $("tmInfo").textContent = `${$("tmInfo").textContent.split(" ")[0]} · +${n} ТУ`;
  alert(`В ТМ добавлено ${n} подтверждённых пар (с контекстом для CM)`);
}

// ---- QA-on-confirm ----
async function qaBeforeConfirm() {
  if (!SETTINGS.qaConfirm || selected < 0) return true;
  const seg = segments[selected];
  if (!seg.target) return true;
  const issues = filterQaByProfile(await invoke("qa_pair", { src: seg.source, tgt: seg.target }));
  if (!issues.length) return true;
  return confirm(
    "QA нашла замечания:\n" +
      issues.map((i) => `- [${i[0]}] ${i[1]}`).join("\n") +
      "\n\nВсё равно подтвердить сегмент?"
  );
}

// ---- concordance ----
async function doConcordance() {
  const q = $("concordanceQuery").value.trim();
  if (!q) return;
  if (!tmPath) {
    alert("Сначала откройте ТМ");
    return;
  }
  const res = await invoke("tm_concordance", { path: tmPath, query: q, limit: 20 });
  const list = $("concordanceList");
  list.innerHTML = "";
  if (!res.length) {
    list.innerHTML = "<em>Не найдено</em>";
    return;
  }
  for (const r of res) {
    const div = document.createElement("div");
    div.className = "conc-row";
    div.innerHTML = `<div class="src">${esc(r.source)}</div><div class="trg">${esc(r.target)}</div>`;
    div.addEventListener("click", () => {
      if (selected >= 0) {
        segments[selected].target = r.target;
        renderWindow();
      }
    });
    list.appendChild(div);
  }
}
$("btnConcordance").addEventListener("click", doConcordance);
$("concordanceQuery").addEventListener("keydown", (e) => {
  if (e.key === "Enter") doConcordance();
});

// ---- QA checks ----
function selectSegmentBySegId(segId) {
  const idx = segments.findIndex((s) => s.segId === segId);
  if (idx < 0) return;
  selected = idx;
  viewport.scrollTop = Math.max(0, idx * ROW_H - 100);
  renderWindow();
  showMatchPanel(segments[selected]);
}

$("btnQaReport").addEventListener("click", async () => {
  if (!segments.length) { alert("Документ не открыт"); return; }
  const out = prompt("Файл отчёта:", $("docPath").value.replace(/\.sdlxliff$/i, "") + "-qa.txt");
  if (!out) return;
  const lines = [];
  for (let i = 0; i < segments.length; i++) {
    const seg = segments[i];
    const issues = filterQaByProfile(await invoke("qa_pair", { src: seg.source, tgt: seg.target || "" }));
    if (issues.length)
      lines.push(`Сегмент ${i + 1}:\n` + issues.map((x) => `  - [${x[0]}] ${x[1]}`).join("\n"));
  }
  await invoke("save_text_file", {
    path: out,
    content: lines.length ? lines.join("\n\n") : "Замечаний не найдено",
  });
  alert("Отчёт сохранён: " + out + "\n(" + lines.length + " сегментов с замечаниями)");
});

$("btnQaCheck").addEventListener("click", async () => {
  const path = $("docPath").value.trim();
  if (!path) {
    alert("Документ не открыт");
    return;
  }
  const issues = await invoke("doc_qa", { path });
  const list = $("qaList");
  const errors = issues.filter((i) => i.severity === "error").length;
  $("qaSummary").textContent = `${issues.length} (${errors} ошибок)`;
  list.innerHTML = "";
  if (!issues.length) {
    list.innerHTML = "<em>Проблем не найдено ✔</em>";
    return;
  }
  for (const it of issues) {
    const div = document.createElement("div");
    div.className = "qa-row";
    div.innerHTML =
      `<span class="qa-badge ${it.severity}">${it.severity === "error" ? "E" : "W"}</span>` +
      `<span>сегм. ${esc(it.seg_id)}: <span class="qa-code">${esc(it.code)}</span> — ${esc(it.message)}</span>`;
    div.addEventListener("click", () => selectSegmentBySegId(it.seg_id));
    list.appendChild(div);
  }
});

// ---- MT translate ----
async function mtTranslateText(text, prevText) {
  const p = SETTINGS.mtProvider || "openai";
  const targetLang =
    ((document.querySelector("#gridHeader .src").textContent.split("→")[1]) || "ru").trim();
  if (p === "deepl") {
    if (!SETTINGS.mtKey) throw "DeepL: укажите ключ в Параметрах";
    return await invoke("deepl_translate", { key: SETTINGS.mtKey, text, targetLang });
  }
  if (p === "google") {
    if (!SETTINGS.mtKey) throw "Google: укажите API-ключ в Параметрах";
    return await invoke("google_translate", { key: SETTINGS.mtKey, text, targetLang });
  }
  if (p === "ms") {
    if (!SETTINGS.mtKey) throw "Microsoft: укажите ключ и регион в Параметрах";
    return await invoke("ms_translate", { key: SETTINGS.mtKey, region: SETTINGS.msRegion || "global", text, targetLang });
  }
  const endpoint = SETTINGS.mtEndpoint, api_key = SETTINGS.mtKey, model = SETTINGS.mtModel;
  if (!endpoint || !api_key || !model) throw "MT не настроен: Дополнительно → Параметры…";
  return await invoke("mt_translate", {
    endpoint,
    api_key,
    model,
    target_language: targetLang,
    text,
    terms: termHitsFor(text),
    context_before: prevText || "",
  });
}
async function mtTranslateOne() {
  if (selected < 0) {
    alert("Сегмент не выбран");
    return;
  }
  const seg = segments[selected];
  if (!seg?.source) return;
  $("edInfo").textContent = "MT…";
  try {
    const prev = selected > 0 ? segments[selected - 1].source || "" : "";
    const res = await mtTranslateText(seg.source, prev);
    seg.target = res;
    fillEditor(seg);
    renderWindow();
  } catch (e) {
    alert("Ошибка MT: " + e);
  }
  $("edInfo").textContent = "";
}

// term hits for the MT prompt
function termHitsFor(sourceText) {
  if (!terms.length) return [];
  const src = sourceText.toLowerCase();
  return terms
    .filter((t) => src.includes(t.source.toLowerCase()))
    .map((t) => [t.source, t.target]);
}

// ---- batch MT: translate all untranslated segments ----
let mtBatchRunning = false;
async function mtTranslateBatch() {
  if (mtBatchRunning) return;
  const p = SETTINGS.mtProvider || "openai";
  if (p === "openai" && (!SETTINGS.mtEndpoint || !SETTINGS.mtKey || !SETTINGS.mtModel)) {
    alert("MT не настроен: Дополнительно → Параметры… → Машинный перевод");
    return;
  }
  if (p !== "openai" && !SETTINGS.mtKey) {
    alert("MT не настроен: Дополнительно → Параметры…");
    return;
  }
  const targets = segments
    .map((s, i) => ({ s, i }))
    .filter(({ s }) => !s.target && s.source);
  if (!targets.length) {
    alert("Нет сегментов без перевода");
    return;
  }
  const targetLang =
    ((document.querySelector("#gridHeader .src").textContent.split("→")[1]) || "the target language").trim();
  mtBatchRunning = true;
  const info = $("docInfo");
  let done = 0, failed = 0;
  for (const { s, i } of targets) {
    info.textContent = `MT: ${done + failed}/${targets.length} …`;
    try {
      const prev = i > 0 ? segments[i - 1].source || "" : "";
      const res = await mtTranslateText(s.source, prev);
      s.target = res;
    } catch (e) {
      failed++;
      console.error("MT batch error at seg", i, e);
    }
    done++;
    if (i >= viewportFirstVisible() - 5 && i <= viewportFirstVisible() + 60) renderWindow();
  }
  renderWindow();
  info.textContent = `MT завершён: ${done - failed} ок${failed ? `, ${failed} ошибок` : ""}`;
  mtBatchRunning = false;
}

function viewportFirstVisible() {
  return Math.max(0, Math.floor(viewport.scrollTop / ROW_H));
}

// ---- TBX terminology ----
let terms = [];

function renderTerms() {
  const list = $("termsList");
  if (selected < 0 || !terms.length) {
    list.innerHTML = "";
    return;
  }
  const src = (segments[selected]?.source || "").toLowerCase();
  const hits = terms.filter((t) => src.includes(t.source.toLowerCase()));
  list.innerHTML = "";
  if (!hits.length) {
    list.innerHTML = "<em>Терминов в сегменте нет</em>";
    return;
  }
  for (const t of hits) {
    const div = document.createElement("div");
    div.className = "conc-row";
    div.innerHTML = `<div class="src">${esc(t.source)}</div><div class="trg">${esc(t.target)}</div>`;
    div.addEventListener("click", () => {
      if (selected < 0) return;
      const s = segments[selected];
      const trg = s.target || "";
      if (!trg) {
        s.target = t.target;
      } else {
        const re = new RegExp(escapeRegExp(t.source), "gi");
        if (re.test(trg)) {
          s.target = trg.replace(new RegExp(escapeRegExp(t.source), "gi"), t.target);
        } else {
          s.target = trg + " " + t.target;
        }
      }
      renderWindow();
    });
    list.appendChild(div);
  }
}

function escapeRegExp(s) {
  return s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

$("btnLoadTbx").addEventListener("click", async () => {
  const p = $("tbxPath").value.trim();
  if (!p) return;
  try {
    terms = await invoke("tbx_load", { path: p });
    $("tbxInfo").textContent = `${terms.length} пар`;
    renderTerms();
  } catch (e) {
    alert("Ошибка загрузки TBX: " + e);
  }
});


// ---- find & replace ----
$("btnFind").addEventListener("click", () => $("findDlg").classList.toggle("hidden"));
$("findClose").addEventListener("click", () => $("findDlg").classList.add("hidden"));
$("findNext").addEventListener("click", () => findInDoc(false));
$("findPrev").addEventListener("click", () => findInDoc(true));
$("replaceAll").addEventListener("click", () => replaceInDoc(true));
$("replaceOne").addEventListener("click", () => replaceInDoc(false));
$("findWhat").addEventListener("keydown", (e) => { if (e.key === "Enter") findInDoc(false); });
function findTargets() {
  return $("findScope").value === "source"
    ? segments.map((s) => s.source)
    : segments.map((s) => s.target || "");
}
function useRegex() { return $("findRegex").checked; }
function makeRe(q, cs, global) {
  try {
    return new RegExp(q, (cs ? "" : "i") + (global ? "g" : ""));
  } catch (e) {
    $("findCount").textContent = "ошибка в RegEx";
    return null;
  }
}
function findInDoc(backwards) {
  const q = $("findWhat").value;
  if (!q || !segments.length) return;
  const hay = findTargets();
  const norm = (x) => ($("findCase").checked ? x : x.toLowerCase());
  let i = selected;
  if (useRegex()) {
    const re = makeRe(q, $("findCase").checked, false);
    if (!re) return;
    for (let k = 1; k <= segments.length; k++) {
      const idx = backwards ? (i - k + segments.length * 2) % segments.length : (i + k) % segments.length;
      const m = re.exec(hay[idx]);
      if (m) {
        selected = idx;
        renderWindow();
        fillEditor(segments[idx]);
        if ($("findScope").value === "target") {
          $("edTarget").focus();
          $("edTarget").setSelectionRange(m.index, m.index + m[0].length);
        }
        $("findCount").textContent = `сегмент ${idx + 1}`;
        return;
      }
    }
    $("findCount").textContent = "не найдено";
    return;
  }
  const nq = norm(q);
  for (let k = 1; k <= segments.length; k++) {
    const idx = backwards ? (i - k + segments.length * 2) % segments.length : (i + k) % segments.length;
    const pos = norm(hay[idx]).indexOf(nq);
    if (pos >= 0) {
      selected = idx;
      renderWindow();
      fillEditor(segments[idx]);
      if ($("findScope").value === "target") {
        $("edTarget").focus();
        $("edTarget").setSelectionRange(pos, pos + q.length);
      }
      $("findCount").textContent = `сегмент ${idx + 1}`;
      return;
    }
  }
  $("findCount").textContent = "не найдено";
}
function replaceInDoc(all) {
  const q = $("findWhat").value, r = $("replaceWith").value;
  if (!q || !segments.length) return;
  const cs = $("findCase").checked;
  const inTarget = $("findScope").value === "target";
  let count = 0;
  const re = useRegex()
    ? makeRe(q, cs, true)
    : new RegExp(q.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), cs ? "g" : "gi");
  if (!re) return;
  const order = all
    ? segments.map((_, i) => i)
    : (selected >= 0 ? [selected] : []);
  for (const i of order) {
    const seg = segments[i];
    if (inTarget) {
      if (!seg.target) continue;
      const before = seg.target;
      seg.target = before.replace(re, r);
      if (seg.target !== before) count++;
    } else {
      // replace in source is not possible in a bilingual file — search only
      if (norm(segments[i].source).includes(cs ? q : q.toLowerCase())) count++;
    }
  }
  markDirty();
  renderWindow();
  $("findCount").textContent = all ? `заменено в ${count} сегментах` : `сегмент ${selected + 1}`;
}
function norm(x) { return $("findCase").checked ? x : x.toLowerCase(); }

// ---- merge / split segments ----
$("edMerge").addEventListener("click", () => {
  if (selected < 0 || selected >= segments.length - 1) {
    alert("Нужен сегмент, за которым есть следующий");
    return;
  }
  if (!confirm("Объединить с следующим сегментом?")) return;
  const a = segments[selected], b = segments[selected + 1];
  a.source = a.source + " " + b.source;
  a.target = (a.target || "") + (b.target ? (a.target ? " " : "") + b.target : "");
  a.para_source = a.source;
  segments.splice(selected + 1, 1);
  markDirty();
  renderWindow();
  fillEditor(segments[selected]);
  showMatchPanel(segments[selected]);
});
$("edSplit").addEventListener("click", () => {
  if (selected < 0) return;
  const seg = segments[selected];
  const src = seg.source;
  // split before the sentence nearest to the caret in the source preview
  const ends = [...src.matchAll(/[.!?]+\s/g)].map((m) => m.index + m[0].length);
  if (!ends.length || ends.length < 1) {
    alert("В источнике нет границы предложений — делить не на что");
    return;
  }
  const caret = edCaretRatio() * src.length;
  let splitAt = ends[0];
  for (const e of ends) { if (e <= caret) splitAt = e; else break; }
  if (splitAt >= src.length) splitAt = ends[ends.length - 1];
  const s1 = src.slice(0, splitAt).trim(), s2 = src.slice(splitAt).trim();
  if (!s1 || !s2) { alert("Граница деления оказалась на краю сегмента"); return; }
  if (!confirm(`Разделить на:\n1) ${s1}\n2) ${s2}`)) return;
  const t = seg.target || "";
  let t1 = t, t2 = "";
  if (t) {
    // split the translation proportionally by sentence ends
    const te = [...t.matchAll(/[.!?]+\s/g)].map((m) => m.index + m[0].length);
    const ratio = splitAt / src.length;
    const cut = te.length ? te[Math.min(te.length - 1, Math.round(ratio * te.length) - 0)] : Math.round(t.length * ratio);
    t1 = t.slice(0, cut).trim(); t2 = t.slice(cut).trim();
  }
  seg.source = s1; seg.target = t1 || null; seg.para_source = s1;
  const nu = { ...seg, segId: seg.segId + "x", source: s2, target: t2 || null, para_source: s2, status: null, comment: null };
  segments.splice(selected + 1, 0, nu);
  markDirty();
  renderWindow();
  fillEditor(segments[selected]);
});
function edCaretRatio() {
  // the editor edits the target; the split point is chosen by the target caret ratio
  const el = $("edTarget");
  return el.selectionLength === undefined || el.value.length === 0
    ? 0.5
    : el.selectionStart / el.value.length;
}

// ---- AutoSuggest (terms + TM) in the target field ----
let asTimer = null, asItems = [], asActive = -1;
$("edTarget").addEventListener("input", () => {
  markDirty();
  clearTimeout(asTimer);
  asTimer = setTimeout(showAutoSuggest, 250);
  clearTimeout(qaTimer);
  qaTimer = setTimeout(realtimeQa, 350);
  updateLen();
});
let qaTimer = null;
async function realtimeQa() {
  if (!SETTINGS.qaRealtime || selected < 0 || !$("edTarget").value.trim()) {
    $("edQa").innerHTML = "";
    return;
  }
  const seg = segments[selected];
  try {
    const issues = await invoke("qa_pair", { src: seg.source, tgt: $("edTarget").value });
    const filtered = filterQaByProfile(issues);
    $("edQa").innerHTML = filtered.length
      ? "⚠ " + filtered.map((i) => `<span class="qa-inline">[${esc(i[0])}] ${esc(i[1])}</span>`).join(" · ")
      : "";
  } catch (e) { $("edQa").innerHTML = ""; }
}
function filterQaByProfile(issues) {
  return issues.filter(([kind]) => {
    if (kind.startsWith("тег")) return SETTINGS.qaTags;
    if (kind.startsWith("числ")) return SETTINGS.qaNumbers;
    if (kind.startsWith("пункт")) return SETTINGS.qaPunct;
    if (kind.startsWith("дослов") || kind.startsWith("literal")) return SETTINGS.qaLiteral;
    return true;
  });
}
function updateLen() {
  const lim = SETTINGS.maxLen || 0;
  if (!lim) { $("lenInfo").textContent = ""; return; }
  const n = $("edTarget").value.length;
  $("lenInfo").textContent = `${n}/${lim}`;
  $("lenInfo").style.color = n > lim ? "#d98f8f" : "var(--muted)";
}
$("edTarget").addEventListener("keydown", (e) => {
  if (!asItems.length) return;
  if (e.key === "ArrowDown") { asActive = (asActive + 1) % asItems.length; paintSuggest(); e.preventDefault(); }
  else if (e.key === "ArrowUp") { asActive = (asActive - 1 + asItems.length) % asItems.length; paintSuggest(); e.preventDefault(); }
  else if (e.key === "Tab" && asActive >= 0) { e.preventDefault(); acceptSuggest(asItems[asActive]); }
  else if (e.key === "Escape") { hideSuggest(); }
});
function wordAtCaret() {
  const el = $("edTarget");
  const pos = el.selectionStart;
  const left = el.value.slice(0, pos);
  const m = left.match(/[A-Za-zА-Яа-яЁё'’-]+$/);
  return m ? { word: m[0], start: pos - m[0].length, end: pos } : null;
}
async function showAutoSuggest() {
  const w = wordAtCaret();
  if (!w || w.word.length < 2) { hideSuggest(); return; }
  const lw = w.word.toLowerCase();
  const items = [];
  for (const t of terms) {
    if (t.source.toLowerCase().startsWith(lw) && !items.some((x) => x.text === t.target))
      items.push({ text: t.target, kind: "термин" });
  }
  try {
    const paths = tmPaths();
    const res = paths.length === 1
      ? await invoke("tm_search", { path: paths[0], query: w.word, minScore: 60, limit: 3 })
      : await invoke("tm_search_multi", { paths, query: w.word, minScore: 60, limit: 3 });
    for (const m of res) {
      if (!items.some((x) => x.text === m.target_text))
        items.push({ text: m.target_text, kind: `ТМ ${Math.round(m.score)}%` });
    }
  } catch (e) {}
  if (!items.length) { hideSuggest(); return; }
  asItems = items.slice(0, 6);
  asActive = 0;
  const dd = $("asDropdown");
  dd.innerHTML = asItems
    .map((x, i) => `<div class="as-item ${i === asActive ? "active" : ""}" data-i="${i}"><span>${esc(x.text)}</span><small>${x.kind}</small></div>`)
    .join("");
  dd.classList.remove("hidden");
  dd.querySelectorAll(".as-item").forEach((el) =>
    el.addEventListener("mousedown", () => acceptSuggest(asItems[+el.dataset.i]))
  );
}
function paintSuggest() {
  document.querySelectorAll(".as-item").forEach((el, i) =>
    el.classList.toggle("active", i === asActive)
  );
}
function acceptSuggest(item) {
  const w = wordAtCaret();
  if (w) {
    const el = $("edTarget");
    el.value = el.value.slice(0, w.start) + item.text + el.value.slice(w.end);
    el.selectionStart = el.selectionEnd = w.start + item.text.length;
  }
  hideSuggest();
  $("edTarget").focus();
}
function hideSuggest() { asItems = []; asActive = -1; $("asDropdown").classList.add("hidden"); }
document.addEventListener("click", (e) => {
  if (!e.target.closest("#asDropdown") && e.target !== $("edTarget")) hideSuggest();
});

// ---- merge / split ----
function escapeRe(x) { return x.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"); }
function highlightTerms(text) {
  let out = esc(text);
  const chips = out.match(/\{[^{}]*\}/g);
  if (terms.length) {
    for (const t of terms) {
      const re = new RegExp(escapeRe(esc(t.source)), "gi");
      out = out.replace(re, (m) => `<span class="term-hit">${m}</span>`);
    }
  }
  return out;
}

// ---- theme ----
function applyTheme(t) {
  SETTINGS.theme = t;
  document.body.classList.toggle("light", t === "light");
  localStorage.setItem("catrust-theme", t);
}
applyTheme(localStorage.getItem("catrust-theme") || SETTINGS.theme || "dark");

// ---- package import/export ----
async function openPackage() {
  const pkg = await invoke("pick_file", {
    filterName: "Пакет проекта (.sdlppx / .mqxlz)",
    extensions: ["sdlppx", "mqxlz"],
  });
  if (!pkg) return;
  const projectDir = pkg.replace(/\.(sdlppx|mqxlz)$/i, "") + "-grumpy";
  try {
    const docs = await invoke("pkg_import", { pkgPath: pkg, destDir: projectDir });
    pkgState = { pkgPath: pkg, projectDir };
    if (!docs.length) {
      alert("В пакете не найдено переводимых документов");
      return;
    }
    $("docPath").value = docs[0];
    $("btnOpenDoc").click();
    alert(
      `Пакет распакован в:\n${projectDir}\n\nДокументы для перевода:\n` +
        docs.map((d) => "- " + d).join("\n") +
        `\n\nОткрыт первый (${docs.length} всего). Остальные открывайте кнопкой «Открыть».\n` +
        `После перевода: Файл → Экспорт пакета возврата.`
    );
  } catch (e) {
    alert("Не удалось открыть пакет:\n" + e);
  }
}
async function exportReturn() {
  if (!pkgState) {
    alert("Сначала откройте пакет проекта (Мастера → Открыть пакет проекта)");
    return;
  }
  if (dirty) {
    alert("Сначала сохраните документ");
    return;
  }
  const ext = pkgState.pkgPath.toLowerCase().endsWith(".sdlppx") ? ".sdlrpx" : "-return.mqxlz";
  const out = pkgState.pkgPath.replace(/\.(sdlppx|mqxlz)$/i, "") + ext;
  try {
    const info = await invoke("pkg_export_return", {
      pkgPath: pkgState.pkgPath,
      projectDir: pkgState.projectDir,
      outPath: out,
    });
    alert(`Пакет возврата сохранён:\n${out}\n(${info})`);
  } catch (e) {
    alert("Ошибка экспорта:\n" + e);
  }
}

// ---- TM maintenance ----
let maintOffset = 0;
async function openTmMaint() {
  if (!tmPath) { alert("Сначала откройте ТМ (Мастера → Открыть память переводов)"); return; }
  $("tmMaintDlg").classList.remove("hidden");
  $("maintQuery").value = "";
  maintOffset = 0;
  maintLoad();
}
async function maintLoad() {
  const q = $("maintQuery").value.trim();
  const res = await invoke("tm_list", { path: tmPath, query: q || null, offset: maintOffset, limit: 40 });
  const [total, items] = res;
  $("maintInfo").textContent = `${total} ТУ${q ? ` по запросу «${q}»` : ""} · страница с ${maintOffset + 1}`;
  const list = $("maintList");
  list.innerHTML = "";
  const head = document.createElement("div");
  head.className = "maint-row";
  head.innerHTML = `<b>id</b><b>Источник</b><b>Перевод</b><span class="usage">исп.</span><span></span>`;
  list.appendChild(head);
  for (const [id, src, tgt, usage] of items) {
    const row = document.createElement("div");
    row.className = "maint-row";
    row.innerHTML = `
      <span class="usage">${id}</span>
      <span class="src" title="${esc(src)}">${esc(src)}</span>
      <span class="trg" title="${esc(tgt)}">${esc(tgt)}</span>
      <span class="usage">${usage}</span>
      <span><button data-del="${id}" title="Удалить">✕</button><button data-edit="${id}" title="Править перевод">✎</button></span>`;
    list.appendChild(row);
  }
  list.querySelectorAll("[data-del]").forEach((b) =>
    b.addEventListener("click", async () => {
      if (!confirm("Удалить ТУ " + b.dataset.del + "?")) return;
      const n = await invoke("tm_delete", { path: tmPath, ids: [+b.dataset.del] });
      maintLoad();
      $("tmInfo").textContent = `ТМ: обновлено (${n} удалено)`;
    })
  );
  list.querySelectorAll("[data-edit]").forEach((b) =>
    b.addEventListener("click", async () => {
      const id = +b.dataset.edit;
      const row = b.closest(".maint-row");
      const cur = row.querySelector(".trg").textContent;
      const nt = prompt("Новый перевод:", cur);
      if (nt === null || nt === cur) return;
      await invoke("tm_edit", { path: tmPath, id, target: nt });
      maintLoad();
    })
  );
  // pagination
  const nav = document.createElement("div");
  nav.className = "fd-row";
  nav.style.marginTop = "8px";
  nav.innerHTML = `<button id="maintPrev">← назад</button><button id="maintNext">вперёд →</button>`;
  list.appendChild(nav);
  nav.querySelector("#maintPrev").addEventListener("click", () => {
    maintOffset = Math.max(0, maintOffset - 40);
    maintLoad();
  });
  nav.querySelector("#maintNext").addEventListener("click", () => {
    maintOffset += 40;
    maintLoad();
  });
}
$("maintSearch").addEventListener("click", () => { maintOffset = 0; maintLoad(); });
$("maintQuery").addEventListener("keydown", (e) => { if (e.key === "Enter") { maintOffset = 0; maintLoad(); } });
$("maintClose").addEventListener("click", () => $("tmMaintDlg").classList.add("hidden"));
$("maintDedupe").addEventListener("click", async () => {
  if (!confirm("Удалить дубликаты (одинаковые источник+перевод)?")) return;
  const n = await invoke("tm_dedupe", { path: tmPath });
  alert(n ? `Удалено ${n} дубликатов` : "Дубликатов не найдено");
  maintLoad();
});
$("maintExport").addEventListener("click", async () => {
  const out = prompt("Файл TMX:", tmPath.replace(/\.catdb$/i, "") + ".tmx");
  if (!out) return;
  try {
    const msg = await invoke("tm_export_tmx", { path: tmPath, outPath: out });
    alert("Экспортировано в TMX: " + out + "\n" + msg);
  } catch (e) {
    alert("Ошибка экспорта: " + e);
  }
});

// ---- review mode ----
let reviewMode = false;
function toggleReview() {
  reviewMode = !reviewMode;
  const items = [...document.querySelectorAll('[data-act="toggle-review"]')];
  items.forEach((b) => b.textContent = reviewMode ? "Режим ревью ✓" : "Режим ревью");
  $("edInfo").textContent = reviewMode ? "ревью-режим включён" : "ревью-режим выключен";
}

// ---- statistics ----
function wordCount(text) {
  return (text || "").split(/[\s\u00A0]+/).filter((w) => /[A-Za-zА-Яа-яЁё0-9]/.test(w)).length;
}
$("btnStats").addEventListener("click", () => {
  if (!segments.length) { alert("Документ не открыт"); return; }
  const st = { ns: 0, draft: 0, tr: 0, atr: 0, rej: 0, apr: 0, other: 0 };
  let words = 0, wordsDone = 0, chars = 0;
  for (const s of segments) {
    const w = wordCount(s.source);
    words += w; chars += (s.source || "").length;
    if (s.target) wordsDone += w;
    switch (s.status || "") {
      case "": st.ns++; break;
      case "Draft": st.draft++; break;
      case "Translated": st.tr++; break;
      case "ApprovedTranslation": st.atr++; break;
      case "RejectedTranslation": st.rej++; break;
      case "ApprovedSignOff": st.apr++; break;
      default: st.other++;
    }
  }
  const total = segments.length;
  const confirmed = st.tr + st.atr + st.apr;
  const pct = total ? Math.round((confirmed / total) * 100) : 0;
  alert(
    `Статистика документа\n\n` +
    `Сегментов: ${total}\n` +
    `Слов в источнике: ${words} (${chars} символов)\n\n` +
    `Не переведён: ${st.ns}\nЧерновик: ${st.draft}\nПереведено: ${st.tr}\n` +
    `Перевод утверждён: ${st.atr}\nОтклонён: ${st.rej}\nУтверждён: ${st.apr}\n` +
    (st.other ? `Прочие: ${st.other}\n` : "") +
    `\nГотовность по сегментам: ${pct}%\nПереведено слов: ${wordsDone} из ${words}`
  );
});

// ---- spell checking (Орфография) ----
let dictCache = null; // {path, words:Set}
async function loadDict() {
  if (!SETTINGS.dictPath) { alert("Укажите словарь в Параметрах → Орфография"); return null; }
  if (dictCache && dictCache.path === SETTINGS.dictPath) return dictCache.words;
  try {
    const text = await invoke("read_text_file", { path: SETTINGS.dictPath });
    const words = new Set();
    let first = true;
    for (const line of text.split(/\r?\n/)) {
      let w = line.trim();
      if (!w) continue;
      if (first) { first = false; if (/^\d+$/.test(w)) continue; } // hunspell count line
      w = w.replace(/\/.*$/, ""); // strip hunspell morphological flags
      if (w && !/^[\d.]+$/.test(w)) words.add(w.toLowerCase());
    }
    dictCache = { path: SETTINGS.dictPath, words };
    return words;
  } catch (e) {
    alert("Не удалось загрузить словарь:\n" + e);
    return null;
  }
}

function spellUnknownWords(text, known) {
  const re = /[A-Za-zА-Яа-яЁё][A-Za-zА-Яа-яЁё'’-]*/g;
  const unknown = new Set();
  for (const raw of text.match(re) || []) {
    if (SETTINGS.skipUpper && raw === raw.toUpperCase() && /[A-ZА-ЯЁ]/.test(raw)) continue;
    if (SETTINGS.skipUrls && (raw.includes(".") || raw.includes("@") || /^https?:/i.test(text))) continue;
    if (SETTINGS.skipDigits && /\d/.test(raw)) continue;
    if (!known.has(raw.toLowerCase())) unknown.add(raw);
  }
  return [...unknown];
}

$("btnSpell").addEventListener("click", async () => {
  if (!segments.length) { alert("Документ не открыт"); return; }
  if (!SETTINGS.spellCheck) { alert("Орфография выключена: Дополнительно → Параметры… → Орфография"); return; }
  const dict = await loadDict();
  if (!dict) return;
  const known = new Set([...dict, ...userWords.map((w) => w.toLowerCase())]);
  const out = [];
  for (let i = 0; i < segments.length; i++) {
    const t = segments[i].target;
    if (!t) continue;
    const unknown = spellUnknownWords(t, known);
    if (unknown.length) out.push({ i, words: unknown });
  }
  const list = $("spellList");
  if (!out.length) {
    list.innerHTML = "<em>Орфографических вопросов не найдено</em>";
    $("spellInfo").textContent = "";
    return;
  }
  $("spellInfo").textContent = `${out.length} сегм. с вопросами`;
  list.innerHTML = "";
  for (const r of out) {
    const div = document.createElement("div");
    div.className = "match";
    div.innerHTML = `<div>Сегмент ${r.i + 1}: ` +
      r.words.map((w) => `<span class="spell-unk" data-w="${esc(w)}" title="клик — добавить в пользовательский словарь">${esc(w)}</span>`).join(", ") +
      `</div>`;
    list.appendChild(div);
  }
  list.querySelectorAll(".spell-unk").forEach((el) => {
    el.addEventListener("click", () => {
      userWords.push(el.dataset.w);
      localStorage.setItem("catrust-userwords", JSON.stringify(userWords));
      el.style.textDecoration = "line-through";
      el.title = "добавлено в пользовательский словарь";
    });
  });
});

// ---- pretranslate from TM ----
async function pretranslate() {
  const tm = tmPath;
  const doc = $("docPath").value.trim();
  if (!tm || !doc) {
    alert("Нужны открытые ТМ и документ");
    return;
  }
  const threshold = parseFloat(SETTINGS.pretransMin || "70");
  const info = $("docInfo");
  info.textContent = "Предперевод…";
  try {
    const stats = await invoke("pretranslate", { path: doc, tmPath: tm, threshold });
    info.textContent = `Предперевод: ${stats.filled}/${stats.total} заполнено (${stats.exact} точных)`;
    // reopen to see results
    const reloaded = await invoke("read_bilingual", { path: doc, sentences: false });
    segments = reloaded.segments;
    selected = -1;
    renderWindow();
    alert(
      `Готово!\nСегментов без перевода: ${stats.total}\nЗаполнено из ТМ: ${stats.filled}\nТочных совпадений: ${stats.exact}\n\nСохранено в:\n${stats.saved_to}`
    );
  } catch (e) {
    info.textContent = "";
    alert("Ошибка предперевода: " + e);
  }
}


// ---- drag & drop + file associations ----
async function openAnyPath(path) {
  const low = (path || "").toLowerCase();
  if (low.endsWith(".catdb")) {
    $("docPath").value = path;
    await openTm(path);
    return;
  }
  if (low.endsWith(".sdlppx") || low.endsWith(".mqxlz")) {
    const projectDir = path.replace(/\.(sdlppx|mqxlz)$/i, "") + "-grumpy";
    try {
      const docs = await invoke("pkg_import", { pkgPath: path, destDir: projectDir });
      pkgState = { pkgPath: path, projectDir };
      if (docs.length) {
        $("docPath").value = docs[0];
        $("btnOpenDoc").click();
      }
      alert(`Пакет распакован в ${projectDir}\nДокументы: ${docs.length}`);
    } catch (e) { alert("Ошибка пакета: " + e); }
    return;
  }
  if (low.endsWith(".sdlxliff") || low.endsWith(".xlf") || low.endsWith(".xliff") || low.endsWith(".mqxliff")) {
    $("docPath").value = path;
    $("btnOpenDoc").click();
    return;
  }
  alert("Неизвестный тип файла: " + path);
}
(async () => {
  try {
    const t = window.__TAURI__;
    const listen = t?.event?.listen;
    if (!listen) return;
    await listen("tauri://file-drop", (e) => {
      const paths = (e.payload || []).map((p) => (typeof p === "string" ? p : p.path)).filter(Boolean);
      if (paths.length) openAnyPath(paths[0]);
    });
    await listen("open-file-arg", (e) => openAnyPath(e.payload));
  } catch (err) {}
})();

// ---- batch pretranslate across a folder ----
async function pretranslateFolder() {
  if (!tmPath) { alert("Сначала откройте ТМ (Мастера → Открыть память переводов)"); return; }
  const folder = prompt("Папка с файлами (.sdlxliff/.xlf):", "D:////");
  if (!folder) return;
  $("docInfo").textContent = "предперевод по папке…";
  try {
    const res = await invoke("pretranslate_folder", {
      folder,
      tmPath: tmPath,
      threshold: SETTINGS.pretransMin || 70,
    });
    const lines = res.map(([p, filled, total]) => {
      const name = p.split(/[\\/]/).pop();
      return filled === undefined || total === -1 || String(total) === "18446744073709551615"
        ? `- ${name}: ошибка`
        : `- ${name}: заполнено ${filled} из ${total}`;
    });
    alert("Предперевод по папке завершён:\n" + lines.join("\n"));
    $("docInfo").textContent = "";
  } catch (e) {
    alert("Ошибка: " + e);
    $("docInfo").textContent = "";
  }
}

// ---- alignment into TM ----
async function alignIntoTm() {
  if (!tmPath) { alert("Сначала откройте ТМ (Мастера → Открыть память переводов)"); return; }
  const srcFile = await invoke("pick_file", { filterName: "Исходный документ", extensions: ["txt", "docx", "md", "po"] });
  if (!srcFile) return;
  const tgtFile = await invoke("pick_file", { filterName: "Перевод (тот же порядок абзацев)", extensions: ["txt", "docx", "md", "po"] });
  if (!tgtFile) return;
  $("docInfo").textContent = "выравнивание…";
  try {
    const src = await invoke("read_source_sentences", { path: srcFile });
    const tgt = await invoke("read_source_sentences", { path: tgtFile });
    const pairs = await invoke("align_texts", { srcSents: src, tgtSents: tgt });
    const data = pairs.map(([i, j]) => [src[i], tgt[j]]);
    const n = await invoke("tm_add_aligned", { path: tmPath, pairs: data });
    $("docInfo").textContent = "";
    alert(
      `Выравнивание завершено:\nпредложений в источнике: ${src.length}\nв переводе: ${tgt.length}\n` +
      `сопоставлено пар: ${pairs.length}\nв ТМ добавлено: ${n}\n\n` +
      data.slice(0, 5).map(([a, b]) => `- ${a.slice(0, 40)} ⇒ ${b.slice(0, 40)}`).join("\n")
    );
  } catch (e) {
    alert("Ошибка выравнивания: " + e);
    $("docInfo").textContent = "";
  }
}

// ---- document preview ----
function showPreview() {
  if (!segments.length) { alert("Документ не открыт"); return; }
  const html = segments
    .map((s) => `<p>${renderSrcRich(s.source)}</p>`)
    .join("");
  $("previewBody").innerHTML = html;
  $("previewDlg").classList.remove("hidden");
}
$("previewClose").addEventListener("click", () => $("previewDlg").classList.add("hidden"));

// ---- keyboard shortcuts (Trados-style rhythm) ----
document.addEventListener("keydown", (e) => {
  const inField = ["TEXTAREA", "INPUT", "SELECT"].includes(document.activeElement?.tagName);
  if (e.ctrlKey && e.key === "Enter") {
    e.preventDefault();
    if (selected >= 0) {
      // Ctrl+Enter: confirm + next untranslated; Ctrl+Shift+Enter: next in order
      applyEditor("Translated");
      jumpToNext(!e.shiftKey);
    }
    return;
  }
  if (e.altKey && e.key === "Insert") {
    e.preventDefault();
    if (selected >= 0) $("edTarget").value = segments[selected].source;
    return;
  }
  if (e.key === "F3") {
    e.preventDefault();
    const sel = window.getSelection().toString().trim();
    $("concordanceQuery").value = sel || (selected >= 0 ? segments[selected].source.split(/\s+/)[0] : "");
    $("btnConcordance").click();
    return;
  }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
    e.preventDefault();
    $("btnSaveDoc").click();
    return;
  }
  if (e.key === "Escape" && !$("findDlg").classList.contains("hidden")) {
    $("findDlg").classList.add("hidden");
  }
  void inField;
});

// ---- menubar ----
document.querySelectorAll(".menu").forEach((m) => {
  m.querySelector(".menu-title").addEventListener("click", (e) => {
    e.stopPropagation();
    const wasOpen = m.classList.contains("open");
    document.querySelectorAll(".menu.open").forEach((o) => o.classList.remove("open"));
    if (!wasOpen) m.classList.add("open");
  });
  m.querySelector(".dropdown").addEventListener("click", (e) => e.stopPropagation());
});
document.addEventListener("click", () => {
  document.querySelectorAll(".menu.open").forEach((o) => o.classList.remove("open"));
});

// ---- settings dialog ----
function openSettings() {
  $("setMtEndpoint").value = SETTINGS.mtEndpoint;
  $("setMtKey").value = SETTINGS.mtKey;
  $("setMtModel").value = SETTINGS.mtModel;
  $("setAutoSearch").checked = SETTINGS.autoSearch;
  $("setAutoFill").checked = SETTINGS.autoFill;
  $("setAutoStatus").checked = SETTINGS.autoStatus;
  $("setSpell").checked = SETTINGS.spellCheck;
  $("setSpellUpper").checked = SETTINGS.skipUpper;
  $("setSpellUrls").checked = SETTINGS.skipUrls;
  $("setSpellDigits").checked = SETTINGS.skipDigits;
  $("setDictPath").value = SETTINGS.dictPath;
  $("setPropagate").checked = SETTINGS.propagate;
  $("setPropMin").value = SETTINGS.propMin;
  $("setPropConfirm").checked = SETTINGS.propConfirm;
  $("setQaConfirm").checked = SETTINGS.qaConfirm;
  $("setTmExtra").value = SETTINGS.tmExtra;
  $("setPretransMin").value = SETTINGS.pretransMin;
  $("setMtProvider").value = SETTINGS.mtProvider;
  $("setMsRegion").value = SETTINGS.msRegion || "";
  $("setQaTags").checked = SETTINGS.qaTags;
  $("setQaNumbers").checked = SETTINGS.qaNumbers;
  $("setQaPunct").checked = SETTINGS.qaPunct;
  $("setQaLiteral").checked = SETTINGS.qaLiteral;
  $("setQaRealtime").checked = SETTINGS.qaRealtime;
  $("setMaxLen").value = SETTINGS.maxLen || 0;
  mtProviderFields();
  $("settingsDlg").classList.remove("hidden");
}
function mtProviderFields() {
  const p = $("setMtProvider").value;
  $("setMtEndpoint").parentElement.style.display = p === "openai" ? "" : "none";
  $("setMtModel").parentElement.style.display = p === "openai" ? "" : "none";
  $("setMsRegion").parentElement.style.display = p === "ms" ? "" : "none";
}
$("setMtProvider").addEventListener("change", mtProviderFields);
$("setOk").addEventListener("click", () => {
  SETTINGS.mtEndpoint = $("setMtEndpoint").value.trim();
  SETTINGS.mtKey = $("setMtKey").value.trim();
  SETTINGS.mtModel = $("setMtModel").value.trim();
  SETTINGS.autoSearch = $("setAutoSearch").checked;
  SETTINGS.autoFill = $("setAutoFill").checked;
  SETTINGS.autoStatus = $("setAutoStatus").checked;
  SETTINGS.spellCheck = $("setSpell").checked;
  SETTINGS.skipUpper = $("setSpellUpper").checked;
  SETTINGS.skipUrls = $("setSpellUrls").checked;
  SETTINGS.skipDigits = $("setSpellDigits").checked;
  SETTINGS.dictPath = $("setDictPath").value.trim();
  SETTINGS.propagate = $("setPropagate").checked;
  SETTINGS.propMin = parseInt($("setPropMin").value || "100", 10);
  SETTINGS.propConfirm = $("setPropConfirm").checked;
  SETTINGS.qaConfirm = $("setQaConfirm").checked;
  SETTINGS.tmExtra = $("setTmExtra").value.trim();
  SETTINGS.pretransMin = parseInt($("setPretransMin").value || "70", 10);
  SETTINGS.mtProvider = $("setMtProvider").value;
  SETTINGS.msRegion = $("setMsRegion").value.trim();
  SETTINGS.qaTags = $("setQaTags").checked;
  SETTINGS.qaNumbers = $("setQaNumbers").checked;
  SETTINGS.qaPunct = $("setQaPunct").checked;
  SETTINGS.qaLiteral = $("setQaLiteral").checked;
  SETTINGS.qaRealtime = $("setQaRealtime").checked;
  SETTINGS.maxLen = parseInt($("setMaxLen").value || "0", 10);
  applyTheme(SETTINGS.theme);
  dictCache = null; // reload dictionary on next check
  saveSettings();
  $("settingsDlg").classList.add("hidden");
});
$("btnDictLibre").addEventListener("click", async () => {
  const found = await invoke("detect_libreoffice_dicts");
  if (!found.length) { alert("LibreOffice не найден. Скачайте словарь кнопками справа."); return; }
  const ru = found.find((x) => x.includes("ru_RU"));
  const en = found.find((x) => x.includes("en_"));
  $("setDictPath").value = ru || en || found[0];
  alert("Найдено:\n" + found.join("\n") + "\n\nВ поле подставлен первый подходящий словарь.");
});
async function downloadDict(lang) {
  const urls = {
    ru: "https://raw.githubusercontent.com/LibreOffice/dictionaries/master/ru_RU/ru_RU.dic",
    en: "https://raw.githubusercontent.com/LibreOffice/dictionaries/master/en/en_US.dic",
  };
  const dest = (await invoke("app_data_dir")) + "\\dictionaries\\dict-" + lang + ".dic";
  try {
    const msg = await invoke("download_dictionary", { url: urls[lang], dest });
    $("setDictPath").value = dest;
    alert("Словарь загружен: " + dest + "\n" + msg + "\nЛицензия: BSD/MIT (LibreOffice dictionaries)");
  } catch (e) {
    alert("Не удалось скачать:\n" + e);
  }
}
$("btnDictRu").addEventListener("click", () => downloadDict("ru"));
$("btnDictEn").addEventListener("click", () => downloadDict("en"));

$("btnBrowseDict").addEventListener("click", async () => {
  const p = await invoke("pick_file", {
    filterName: "Словарь (.dic / .txt)",
    extensions: ["dic", "txt"],
  });
  if (p) $("setDictPath").value = p;
});
$("setCancel").addEventListener("click", () => $("settingsDlg").classList.add("hidden"));

// ---- menu actions ----
const ACTIONS = {
  "open-doc": () => $("btnBrowseDoc").click(),
  "save-doc": () => $("btnSaveDoc").click(),
  "pretrans": () => pretranslate(),
  "exit": () => window.close(),
  "copy-source": () => { if (selected >= 0) { $("edTarget").value = segments[selected].source; } },
  "clear-target": () => { if (selected >= 0) { segments[selected].target = null; renderWindow(); fillEditor(segments[selected]); } },
  "qa": () => $("btnQaCheck").click(),
  "find": () => $("btnFind").click(),
  "stats": () => $("btnStats").click(),
  "update-tm": () => updateTm(),
  "propagate": () => {
    if (selected < 0) { alert("Сегмент не выбран"); return; }
    if (!segments[selected].target) { alert("У сегмента нет перевода"); return; }
    const n = propagateTranslation(selected);
    alert(n ? `Перевод распространён на ${n} сегментов` : "Одинаковых сегментов с пустым переводом не найдено");
  },
  "st-ns": () => setStatus(null),
  "st-draft": () => setStatus("Draft"),
  "st-tr": () => setStatus("Translated"),
  "st-atr": () => setStatus("ApprovedTranslation"),
  "st-rej": () => setStatus("RejectedTranslation"),
  "st-apr": () => setStatus("ApprovedSignOff"),
  "toggle-side": () => $("matchPanel").classList.toggle("hidden"),
  "font-up": () => setGridFont(1),
  "font-down": () => setGridFont(-1),
  "toggle-theme": () => applyTheme(SETTINGS.theme === "light" ? "dark" : "light"),
  "settings": openSettings,
  "mt-seg": () => mtTranslateOne(),
  "mt-batch": () => mtTranslateBatch(),
  "open-tm": () => openTmDialog(),
  "open-pkg": () => openPackage(),
  "pretranslate-folder": () => pretranslateFolder(),
  "align-tm": () => alignIntoTm(),
  "preview-doc": () => showPreview(),
  "export-return": () => exportReturn(),
  "tm-maint": () => openTmMaint(),
  "toggle-review": () => toggleReview(),
  "import-sdltm": () => importSdltm(),
  "import-tmx": () => importTmx(),
  "load-tbx": () => $("btnBrowseTbx").click(),
  "about": () => alert("Grumpy CAT 0.1.0\nЛёгкая САТ-система: SQLite ТМ, SDLXLIFF/TMX/PO/MD/DOCX/TBX,\nQA, MT (OpenAI-compatible), предперевод.\nWindows / Linux / macOS"),
  "noop": () => {},
};
function setStatus(code) {
  if (selected < 0) { alert("Сегмент не выбран"); return; }
  segments[selected].status = code;
  renderWindow();
  fillEditor(segments[selected]);
}
function setGridFont(dir) {
  const rows = $("gridRows");
  const cur = parseFloat(getComputedStyle(rows).fontSize || "13");
  rows.style.fontSize = Math.max(10, Math.min(20, cur + dir)) + "px";
  renderWindow();
}
document.querySelectorAll(".dropdown button[data-act]").forEach((b) => {
  b.addEventListener("click", () => {
    document.querySelectorAll(".menu.open").forEach((o) => o.classList.remove("open"));
    const fn = ACTIONS[b.dataset.act];
    if (fn) fn();
  });
});
