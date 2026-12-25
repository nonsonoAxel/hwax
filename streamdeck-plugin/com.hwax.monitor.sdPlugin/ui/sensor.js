const cur = () => find(st.sensorId);
const LIMITS = ["warnAbove", "critAbove"];
Object.assign(EN, {
  label: "Label", mode: "Style", text: "Text only", bar: "Mini bar", graph: "Mini graph", accent: "Color", reset: "Default",
  warn: "Warn above", crit: "Critical above", name: "Default sensor name", empty: "empty = off",
});
Object.assign(IT, {
  label: "Etichetta", mode: "Modalità", text: "Solo testo", bar: "Mini barra", graph: "Mini grafico", accent: "Colore", reset: "Predefinito",
  warn: "Avviso sopra", crit: "Critico sopra", name: "Nome predefinito del sensore", empty: "vuoto = spento",
});

function fill() {
  fillSelect($("sensor"), st.sensorId);
  $("label").placeholder = cur() ? cur().name : t.name;
  for (const k of LIMITS) { $(k).placeholder = t.empty; fillUnit(k); }
  if (!st.accent) $("accent").value = cur() ? cur().color : "#4fa3ff";
}

const fillUnit = (k) => { $(k + "Unit").textContent = limitUnit(cur(), st[k]); };

function load() {
  $("label").value = st.label || "";
  $("mode").value = st.mode || "text";
  for (const k of LIMITS) $(k).value = st[k] ?? "";
  if (st.accent) $("accent").value = st.accent;
}

function set(k, v) {
  if (v === "" || v === undefined) delete st[k]; else st[k] = v;
  save();
  fill();
}

$("sensor").onchange = (e) => set("sensorId", e.target.value);
$("label").oninput = (e) => {
  const v = e.target.value.slice(0, 32).trim();
  if (v) st.label = v; else delete st.label;
  saveSoon();
};
for (const k of LIMITS) $(k).oninput = (e) => {
  const v = e.target.value.trim();
  if (v !== "" && Number.isFinite(Number(v))) st[k] = Number(v); else delete st[k];
  fillUnit(k);
  saveSoon();
};
$("mode").onchange = (e) => set("mode", e.target.value);
$("accent").onchange = (e) => set("accent", e.target.value);
$("reset").onclick = () => { delete st.accent; save(); fill(); };
