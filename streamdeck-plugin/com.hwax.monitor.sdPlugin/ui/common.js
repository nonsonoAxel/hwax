// Shared by the settings panels. Each page adds its texts to EN and IT and defines load() (settings -> fields) and fill() (sensor list -> fields).
let ws, uuid, st = {}, sensors = [], connected = false, disabled = false;
const $ = (i) => document.getElementById(i);
const send = (o) => ws && ws.readyState === 1 && ws.send(JSON.stringify(o));
const ask = () => send({ event: "sendToPlugin", context: uuid, payload: { event: "getSensors" } });
const save = () => send({ event: "setSettings", context: uuid, payload: st });
let lt;
const saveSoon = () => { clearTimeout(lt); lt = setTimeout(save, 300); };
const UNITS = { Celsius: "°C", Percent: "%", Mhz: "GHz", Watt: "W", Volt: "V", Rpm: "RPM", Megabyte: "GB", Gigabyte: "GB", Kbps: "MB/s", Mbps: "MB/s", Hour: "h", Count: "" };
const RAW = { Mhz: [100, "MHz"], Megabyte: [256, "MB"], Kbps: [1024, "KB/s"] };
// Unit a threshold is read in: the one on the key, or the raw one for large numbers (see rawLimit in render.ts).
const limitUnit = (s, v) => { const r = s && RAW[s.unit]; return r && Number(v) >= r[0] ? r[1] : (s && UNITS[s.unit]) || ""; };

const EN = {
  sensor: "Sensor", interval: "Refresh", retry: "Retry", get: "Get HWAX", pick: "— Select a sensor —", gone: "not available",
  off: "External access is turned off in the HWAX settings", down: "HWAX is not running",
};
const IT = {
  sensor: "Sensore", interval: "Aggiornamento", retry: "Riprova", get: "Scarica HWAX", pick: "— Seleziona un sensore —", gone: "non disponibile",
  off: "Accesso esterno disattivato nelle impostazioni di HWAX", down: "HWAX non è in esecuzione",
};
let t = EN;
function language(italian) {
  t = italian ? IT : EN;
  document.documentElement.lang = italian ? "it" : "en";
  for (const e of document.querySelectorAll("[data-t]")) e.textContent = t[e.dataset.t];
}

const find = (id) => sensors.find((s) => s.id === id);

function fillSelect(sel, id) {
  sel.textContent = "";
  const add = (p, v, text) => { const o = document.createElement("option"); o.value = v; o.textContent = text; p.appendChild(o); };
  add(sel, "", t.pick);
  let g, dev;
  for (const s of sensors) {
    const k = s.category + "|" + s.device;
    if (k !== dev) { dev = k; g = document.createElement("optgroup"); g.label = s.device; sel.appendChild(g); }
    add(g, s.id, s.name);
  }
  if (id && !find(id)) add(sel, id, `${id} (${t.gone})`);
  sel.value = id || "";
}

function fillNote() {
  $("note").style.display = connected && sensors.length ? "none" : "flex";
  $("note").firstElementChild.textContent = disabled ? t.off : t.down;
  $("get").style.display = disabled || connected ? "none" : "";
}

$("interval").onchange = (e) => { st.intervalMs = Number(e.target.value); save(); };
$("retry").onclick = ask;
$("get").onclick = () => send({ event: "openUrl", payload: { url: "https://github.com/nonsonoAxel/hwax/releases/latest" } });

window.connectElgatoStreamDeckSocket = (port, id, ev, info, actionInfo) => {
  uuid = id;
  language(/^it/i.test(navigator.language));
  const show = (s) => { st = s || {}; $("interval").value = String(st.intervalMs || 1000); load(); fillNote(); fill(); };
  let saved;
  try { saved = JSON.parse(actionInfo).payload.settings; } catch {}
  show(saved);
  ws = new WebSocket("ws://127.0.0.1:" + port);
  ws.onopen = () => { send({ event: ev, uuid: id }); send({ event: "getSettings", context: id }); ask(); };
  ws.onmessage = (m) => {
    const d = JSON.parse(m.data);
    if (d.event === "didReceiveSettings") show(d.payload.settings);
    else if (d.event === "sendToPropertyInspector" && d.payload && d.payload.event === "sensors") {
      connected = d.payload.connected; disabled = !!d.payload.disabled; sensors = d.payload.sensors; language(d.payload.italian); fillNote(); fill();
    }
  };
};
