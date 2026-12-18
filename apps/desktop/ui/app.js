// Antarmuka shoreline-acq. Memanggil perintah Rust lewat Tauri (withGlobalTauri).
const { invoke } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);
const tableNames = { tide: "01_pasut_jam", annual: "02_rata_tahunan", catalog: "03_citra_lolos_sortir", compare: "04_pasut_saat_akuisisi", water: "05_ndwi_otsu", select: "05a_citra_terpilih_per_tahun", shoreline: "06_garis_pantai", dsas: "08_ringkasan_laju" };
let cfg = localStorage.getItem("cfg") || "";
$("cfg").value = cfg;

function status(msg, isErr) {
  $("status").className = isErr ? "err" : "muted";
  $("status").textContent = msg;
}

function fmt(v, d) {
  if (v === null || v === undefined || v === "") return "";
  if (typeof v === "number") return Number.isInteger(v) && d === 0 ? String(v) : v.toFixed(d ?? 3);
  return String(v);
}

function renderTable(t, maxRows = 2000) {
  const el = document.createElement("div");
  const head = t.columns.map((c) => `<th>${c}</th>`).join("");
  const rows = t.rows.slice(0, maxRows).map((r) =>
    "<tr>" + r.map((c, i) => `<td class="${typeof c === "number" ? "num" : ""}">${fmt(c, t.decimals[i])}</td>`).join("") + "</tr>").join("");
  el.innerHTML = `<h3>${t.title}</h3><div class="tablewrap"><table><thead><tr>${head}</tr></thead><tbody>${rows}</tbody></table></div>` +
    (t.rows.length > maxRows ? `<p class="muted">Menampilkan ${maxRows} dari ${t.rows.length} baris (semua baris ada di CSV/Excel).</p>` : "") +
    `<div class="notes">${t.notes.map((n) => "• " + n).join("<br>")}</div>`;
  return el;
}

function show(view) {
  $("tableView").hidden = view !== "table";
  $("approveView").hidden = view !== "approve";
}

async function refresh() {
  if (!cfg) return;
  try {
    const s = await invoke("project_status", { config: cfg });
    const prov = s.tide_provider ? s.tide_provider.type : "-";
    $("info").textContent = `${s.name} | ${s.years[0]}–${s.years[1]} | pasut: ${prov} | batas awan AOI < ${s.max_cloud}% | keluaran: ${s.output} | disetujui: ${s.approved.length}`;
    document.querySelectorAll("nav button[data-step]").forEach((b) => b.classList.toggle("done", !!s.done[b.dataset.step]));
    document.querySelector('nav button[data-view="approve"]').classList.toggle("done", s.done.approved);
  } catch (e) {
    status(String(e), true);
  }
}

$("load").onclick = () => { cfg = $("cfg").value.trim(); localStorage.setItem("cfg", cfg); refresh(); };
$("pick").onclick = async () => {
  try {
    const f = await window.__TAURI__.dialog.open({ filters: [{ name: "Konfigurasi", extensions: ["toml"] }] });
    if (f) { $("cfg").value = f; $("load").click(); }
  } catch (e) { status(String(e), true); }
};

document.querySelectorAll("nav button[data-step]").forEach((b) => {
  b.onclick = async (ev) => {
    const step = b.dataset.step;
    show("table");
    // klik dengan Shift = tampilkan tabel tersimpan tanpa menjalankan ulang
    if (b.classList.contains("done") && !ev.shiftKey && !confirm("Langkah ini sudah pernah dijalankan. Jalankan ulang? (Batal = tampilkan hasil tersimpan)")) {
      try { const t = await invoke("get_table", { config: cfg, name: tableNames[step] }); $("tableView").replaceChildren(renderTable(t)); } catch (e) { status(String(e), true); }
      return;
    }
    document.querySelectorAll("nav button").forEach((x) => (x.disabled = true));
    status(`Menjalankan langkah "${step}"… (katalog bisa memakan waktu beberapa menit)`);
    try {
      const t = await invoke("run_step", { config: cfg, step });
      $("tableView").replaceChildren(renderTable(t));
      status(`Selesai: ${t.rows.length} baris.`);
    } catch (e) {
      status(String(e), true);
    } finally {
      document.querySelectorAll("nav button").forEach((x) => (x.disabled = false));
      refresh();
    }
  };
});

let acqs = [];
document.querySelector('nav button[data-view="approve"]').onclick = async () => {
  show("approve");
  try {
    acqs = await invoke("get_acquisitions", { config: cfg });
    const s = await invoke("project_status", { config: cfg });
    const approved = new Set(s.approved);
    const rows = acqs.map((a, i) => {
      const d = a.diff_annual_m;
      const cls = d == null ? "" : d >= 0 ? "pos" : "neg";
      return `<tr class="${cls}"><td><input type="checkbox" data-i="${i}" ${approved.has(a.id) ? "checked" : ""}></td>` +
        `<td>${a.id}</td><td>${a.datetime_utc.replace("T", " ").slice(0, 19)}</td><td class="num">${fmt(a.cloud_aoi_pct, 2)}</td>` +
        `<td class="num">${fmt(a.tide_m, 3)}</td><td class="num">${fmt(a.annual_mean_m, 3)}</td><td class="num diff">${fmt(d, 3)}</td><td>${a.tide_stage}</td></tr>`;
    }).join("");
    $("approveTable").innerHTML = `<div class="tablewrap"><table><thead><tr><th></th><th>id_citra</th><th>waktu UTC</th><th>awan AOI %</th><th>pasut (m)</th><th>rata tahunan (m)</th><th>selisih (m)</th><th>fase</th></tr></thead><tbody>${rows}</tbody></table></div>`;
    status(`${acqs.length} citra lolos sortir.`);
  } catch (e) {
    status(String(e), true);
  }
};
const boxes = () => [...document.querySelectorAll("#approveTable input[type=checkbox]")];
$("selAll").onclick = () => boxes().forEach((b) => (b.checked = true));
$("selNone").onclick = () => boxes().forEach((b) => (b.checked = false));
$("selDiff").onclick = () => {
  const m = parseFloat($("maxDiff").value);
  boxes().forEach((b) => { const d = acqs[b.dataset.i].diff_annual_m; b.checked = d != null && Math.abs(d) <= m; });
};
$("saveApprove").onclick = async () => {
  const ids = boxes().filter((b) => b.checked).map((b) => acqs[b.dataset.i].id);
  try { const n = await invoke("approve", { config: cfg, ids }); status(`${n} citra disetujui.`); refresh(); } catch (e) { status(String(e), true); }
};
$("export").onclick = async () => {
  status("Mengekspor…");
  try { const p = await invoke("export", { config: cfg }); status("Diekspor: " + p); } catch (e) { status(String(e), true); }
};
refresh();
