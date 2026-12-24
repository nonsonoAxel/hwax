let ws, uuid, st = {}, sensors = [], connected = false, disabled = false;
const $ = (i) => document.getElementById(i);
const send = (o) => ws && ws.readyState === 1 && ws.send(JSON.stringify(o));
const ask = () => send({ event: "sendToPlugin", context: uuid, payload: { event: "getSensors" } });
const save = () => send({ event: "setSettings", context: uuid, payload: st });
const cur = () => sensors.find((s) => s.id === st.sensorId);
const UNITS = { Celsius: "°C", Percent: "%", Mhz: "MHz", Watt: "W", Volt: "V", Rpm: "RPM", Megabyte: "MB", Gigabyte: "GB", Kbps: "KB/s", Mbps: "MB/s", Hour: "h", Count: "" };

const EN = {
  sensor: "Sensor", label: "Label", mode: "Style", text: "Text only", bar: "Mini bar", graph: "Mini graph", accent: "Color", reset: "Default",
  warn: "Warn above", crit: "Critical above", interval: "Refresh", retry: "Retry", get: "Get HWAX", pick: "— Select a sensor —", gone: "not available",
  off: "External access is turned off in the HWAX settings", down: "HWAX is not running", name: "Default sensor name", empty: "empty = off",
};
const IT = {
  sensor: "Sensore", label: "Etichetta", mode: "Modalità", text: "Solo testo", bar: "Mini barra", graph: "Mini grafico", accent: "Colore", reset: "Predefinito",
  warn: "Avviso sopra", crit: "Critico sopra", interval: "Aggiornamento", retry: "Riprova", get: "Scarica HWAX", pick: "— Seleziona un sensore —", gone: "non disponibile",
  off: "Accesso esterno disattivato nelle impostazioni di HWAX", down: "HWAX non è in esecuzione", name: "Nome predefinito del sensore", empty: "vuoto = spento",
};
let t = EN;
function language(italian) {
  t = italian ? IT : EN;
  document.documentElement.lang = italian ? "it" : "en";
  for (const e of document.querySelectorAll("[data-t]")) e.textContent = t[e.dataset.t];
}

function fill() {
  const sel = $("sensor");
  sel.textContent = "";
  const add = (p, v, text) => { const o = document.createElement("option"); o.value = v; o.textContent = text; p.appendChild(o); };
  add(sel, "", t.pick);
  let g, dev;
  for (const s of sensors) {
    const k = s.category + "|" + s.device;
    if (k !== dev) { dev = k; g = document.createElement("optgroup"); g.label = s.device; sel.appendChild(g); }
    add(g, s.id, s.name);
  }
  if (st.sensorId && !cur()) add(sel, st.sensorId, `${st.sensorId} (${t.gone})`);
  sel.value = st.sensorId || "";
  $("note").style.display = connected && sensors.length ? "none" : "flex";
  $("note").firstElementChild.textContent = disabled ? t.off : t.down;
  $("get").style.display = disabled || connected ? "none" : "";
  $("label").placeholder = cur() ? cur().name : t.name;
  const u = cur() ? UNITS[cur().unit] : "";
  for (const k of LIMITS) $(k).placeholder = u ? `${u} (${t.empty})` : t.empty;
  if (!st.accent) $("accent").value = cur() ? cur().color : "#4fa3ff";
}

function load() {
  $("label").value = st.label || "";
  $("mode").value = st.mode || "text";
  $("interval").value = String(st.intervalMs || 1000);
  for (const k of LIMITS) $(k).value = st[k] ?? "";
  if (st.accent) $("accent").value = st.accent;
  fill();
}

function set(k, v) {
  if (v === "" || v === undefined) delete st[k]; else st[k] = v;
  save();
  fill();
}

$("sensor").onchange = (e) => set("sensorId", e.target.value);
let lt;
$("label").oninput = (e) => {
  const v = e.target.value.slice(0, 32).trim();
  if (v) st.label = v; else delete st.label;
  clearTimeout(lt);
  lt = setTimeout(save, 300);
};
const LIMITS = ["warnAbove", "critAbove"];
for (const k of LIMITS) $(k).oninput = (e) => {
  const v = e.target.value.trim();
  if (v !== "" && Number.isFinite(Number(v))) st[k] = Number(v); else delete st[k];
  clearTimeout(lt);
  lt = setTimeout(save, 300);
};
$("mode").onchange = (e) => set("mode", e.target.value);
$("interval").onchange = (e) => set("intervalMs", Number(e.target.value));
$("accent").onchange = (e) => set("accent", e.target.value);
$("reset").onclick = () => { delete st.accent; save(); fill(); };
$("retry").onclick = ask;
$("get").onclick = () => send({ event: "openUrl", payload: { url: "https://github.com/nonsonoAxel/hwax/releases/latest" } });

window.connectElgatoStreamDeckSocket = (port, id, ev, info, actionInfo) => {
  uuid = id;
  language(/^it/i.test(navigator.language));
  try { st = JSON.parse(actionInfo).payload.settings || {}; } catch { st = {}; }
  load();
  ws = new WebSocket("ws://127.0.0.1:" + port);
  ws.onopen = () => { send({ event: ev, uuid: id }); send({ event: "getSettings", context: id }); ask(); };
  ws.onmessage = (m) => {
    const d = JSON.parse(m.data);
    if (d.event === "didReceiveSettings") { st = d.payload.settings || {}; load(); }
    else if (d.event === "sendToPropertyInspector" && d.payload && d.payload.event === "sensors") {
      connected = d.payload.connected; disabled = !!d.payload.disabled; sensors = d.payload.sensors; language(d.payload.italian); fill();
    }
  };
};
