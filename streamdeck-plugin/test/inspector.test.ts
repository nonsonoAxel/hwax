import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { createContext, runInContext } from "node:vm";

const ui = new URL("../com.hwax.monitor.sdPlugin/ui/", import.meta.url);

type El = { textContent: string; placeholder: string; value?: string; onchange?(e: { target: { value: string } }): void; oninput?(e: { target: { value: string } }): void; dataset: { t?: string }; style: Record<string, string>; children: El[]; appendChild(e: El): void; firstElementChild?: El };
const el = (t?: string): El => {
  const e: El = { textContent: "", placeholder: "", dataset: { t }, style: {}, children: [], appendChild: (c) => void e.children.push(c) };
  return e;
};

/** Runs the real property inspector against a minimal DOM. */
const open = (navLang: string, page = "sensor", settings: object = { sensorId: "gone" }) => {
  const html = readFileSync(new URL(`${page}.html`, ui), "utf8");
  const ids = new Map([...html.matchAll(/ id="(\w+)"/g)].map((m) => [m[1], el()]));
  ids.get("note")!.firstElementChild = el();
  const texts = [...html.matchAll(/data-t="(\w+)"/g)].map((m) => el(m[1]));
  const sockets: { onmessage?: (m: { data: string }) => void }[] = [];
  const sent: { event: string; payload?: any }[] = [];
  const window: Record<string, (...a: unknown[]) => void> = {};
  const ctx = createContext({
    window, clearTimeout, setTimeout,
    navigator: { language: navLang },
    document: { documentElement: {}, getElementById: (i: string) => ids.get(i), createElement: () => el(), querySelectorAll: () => texts },
    WebSocket: class { readyState = 1; constructor() { sockets.push(this as never); } send(m: string) { sent.push(JSON.parse(m)); } },
  });
  for (const [, src] of html.matchAll(/<script src="([\w.]+)"/g)) runInContext(readFileSync(new URL(src!, ui), "utf8"), ctx);
  window.connectElgatoStreamDeckSocket(1, "id", "ev", "{}", JSON.stringify({ payload: { settings } }));
  const n = page === "group" ? "0" : "";
  const all = () => [...texts.map((e) => e.textContent), ids.get("note")!.firstElementChild!.textContent, ids.get("label" + n)!.placeholder, ids.get("warnAbove" + n)!.placeholder, ...ids.get("sensor" + n)!.children.map((c) => c.textContent)];
  const push = (p: object) => sockets[0].onmessage!({ data: JSON.stringify({ event: "sendToPropertyInspector", payload: { event: "sensors", sensors: [], ...p } }) });
  return { all, push, ids, sent };
};

test("property inspector: every text exists in both languages, and HWAX's language wins", () => {
  const en = open("en-GB");
  const it = open("it-IT");
  const a = en.all();
  const b = it.all();
  for (const t of [...a, ...b]) assert.ok(t && !t.includes("undefined"), `missing text in ${JSON.stringify([a, b])}`);
  assert.ok(a.includes("— Select a sensor —") && a.includes("HWAX is not running") && a.includes("gone (not available)"));
  assert.ok(b.includes("— Seleziona un sensore —") && b.includes("HWAX non è in esecuzione") && b.includes("Nome predefinito del sensore"));
  en.push({ connected: false, disabled: true, italian: true });
  assert.ok(en.all().includes("Accesso esterno disattivato nelle impostazioni di HWAX"));
  assert.ok(en.all().includes("Sensore"));
});

const CPU = { id: "cpu.0.temp.tctl", category: "Cpu", unit: "Celsius", device: "Ryzen", name: "CPU Temperature", tag: "CPU", color: "#4FA3FF" };
const GPU = { id: "gpu.0.power.w", category: "Gpu", unit: "Watt", device: "GeForce", name: "Power", tag: "GPU", color: "#7BD88F" };

test("group panel: texts in both languages", () => {
  const settings = { rows: [{ sensorId: "gone" }] };
  for (const [nav, want] of [["en-GB", ["— Select a sensor —", "gone (not available)", "Refresh", "warn"]], ["it-IT", ["— Seleziona un sensore —", "gone (non disponibile)", "Aggiornamento", "avviso"]]] as const) {
    const all = open(nav, "group", settings).all();
    for (const s of all) assert.ok(s && !s.includes("undefined"), JSON.stringify(all));
    for (const w of want) assert.ok(all.includes(w), `${w} in ${JSON.stringify(all)}`);
  }
});

test("group panel: edits one row and leaves the others alone", () => {
  const p = open("en-GB", "group", { rows: [{ sensorId: CPU.id, label: "Chip", warnAbove: 80 }], intervalMs: 500 });
  p.push({ connected: true, sensors: [CPU, GPU] });
  assert.equal(p.ids.get("label0")!.value, "Chip");
  assert.equal(p.ids.get("warnAbove0")!.value, 80);
  assert.equal(p.ids.get("critAbove0")!.placeholder, "critical °C");
  const saved = () => p.sent.filter((m) => m.event === "setSettings").at(-1)!.payload;
  p.ids.get("sensor2")!.onchange!({ target: { value: GPU.id } });
  assert.deepEqual(saved(), { rows: [{ sensorId: CPU.id, label: "Chip", warnAbove: 80 }, {}, { sensorId: GPU.id }, {}], intervalMs: 500 });
  assert.equal(p.ids.get("label2")!.placeholder, "GPU");
  p.ids.get("critAbove0")!.oninput!({ target: { value: "95" } });
  p.ids.get("sensor2")!.onchange!({ target: { value: "" } });
  assert.deepEqual(saved().rows, [{ sensorId: CPU.id, label: "Chip", warnAbove: 80, critAbove: 95 }, {}, {}, {}]);
  p.ids.get("sensor0")!.onchange!({ target: { value: GPU.id } }); // another unit: thresholds and label go
  assert.deepEqual(saved().rows[0], { sensorId: GPU.id });
  assert.equal(p.ids.get("warnAbove0")!.value, "");
});

test("panels name the unit thresholds are read in", () => {
  const VRAM = { id: "gpu.0.vram.used_mb", category: "Gpu", unit: "Megabyte", device: "GeForce", name: "VRAM Used", tag: "VRAM", color: "#7BD88F" };
  const p = open("en-GB", "sensor", { sensorId: VRAM.id, warnAbove: 12, critAbove: 16384 });
  p.push({ connected: true, sensors: [VRAM] });
  assert.deepEqual([p.ids.get("warnAboveUnit")!.textContent, p.ids.get("critAboveUnit")!.textContent], ["GB", "MB"]);
  p.ids.get("critAbove")!.oninput!({ target: { value: "16" } });
  assert.equal(p.ids.get("critAboveUnit")!.textContent, "GB");
  const g = open("en-GB", "group", { rows: [{ sensorId: VRAM.id, warnAbove: 12 }] });
  g.push({ connected: true, sensors: [VRAM] });
  assert.equal(g.ids.get("critAbove0")!.placeholder, "critical GB");
  assert.equal((g.ids.get("warnAbove0") as { title?: string }).title, "Warn above (GB)");
});
