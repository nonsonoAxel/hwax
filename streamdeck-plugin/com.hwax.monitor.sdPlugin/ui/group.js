const N = [0, 1, 2, 3];
const LIMITS = ["warnAbove", "critAbove"];
Object.assign(EN, { row: "Label, limits", label: "Label", warnAbove: "Warn above", critAbove: "Critical above", warnShort: "warn", critShort: "critical" });
Object.assign(IT, { row: "Nome, soglie", label: "Nome", warnAbove: "Avviso sopra", critAbove: "Critico sopra", warnShort: "avviso", critShort: "critico" });
const row = (i) => (Array.isArray(st.rows) && st.rows[i]) || {};
const setRow = (i, r) => { st.rows = N.map((n) => (n === i ? r : row(n))); };

const fillTitle = (k, i) => { const u = limitUnit(find(row(i).sensorId), row(i)[k]); $(k + i).title = t[k] + (u && ` (${u})`); };

function load() {
  for (const i of N) {
    $("label" + i).value = row(i).label || "";
    for (const k of LIMITS) $(k + i).value = row(i)[k] ?? "";
  }
}

function fill() {
  for (const i of N) {
    const s = find(row(i).sensorId);
    fillSelect($("sensor" + i), row(i).sensorId);
    $("label" + i).title = t.label;
    $("label" + i).placeholder = s ? s.tag : t.label;
    for (const k of LIMITS) {
      fillTitle(k, i);
      $(k + i).placeholder = `${k === "warnAbove" ? t.warnShort : t.critShort}${limitUnit(s) ? " " + limitUnit(s) : ""}`;
    }
  }
}

for (const i of N) {
  // Label and thresholds belong to the previous sensor (other unit): drop them.
  $("sensor" + i).onchange = (e) => { setRow(i, e.target.value ? { sensorId: e.target.value } : {}); save(); load(); fill(); };
  $("label" + i).oninput = (e) => {
    const { label, ...r } = row(i);
    const v = e.target.value.slice(0, 16).trim();
    setRow(i, v ? { ...r, label: v } : r);
    saveSoon();
  };
  for (const k of LIMITS) $(k + i).oninput = (e) => {
    const { [k]: old, ...r } = row(i);
    const v = e.target.value.trim();
    setRow(i, v !== "" && Number.isFinite(Number(v)) ? { ...r, [k]: Number(v) } : r);
    fillTitle(k, i);
    saveSoon();
  };
}
