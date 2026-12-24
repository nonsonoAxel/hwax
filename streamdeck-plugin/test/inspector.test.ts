import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { createContext, runInContext } from "node:vm";

const ui = new URL("../com.hwax.monitor.sdPlugin/ui/", import.meta.url);
const html = readFileSync(new URL("sensor.html", ui), "utf8");

type El = { textContent: string; placeholder: string; dataset: { t?: string }; style: Record<string, string>; children: El[]; appendChild(e: El): void; firstElementChild?: El };
const el = (t?: string): El => {
  const e: El = { textContent: "", placeholder: "", dataset: { t }, style: {}, children: [], appendChild: (c) => void e.children.push(c) };
  return e;
};

/** Runs the real property inspector against a minimal DOM. */
const open = (navLang: string) => {
  const ids = new Map([...html.matchAll(/ id="(\w+)"/g)].map((m) => [m[1], el()]));
  ids.get("note")!.firstElementChild = el();
  const texts = [...html.matchAll(/data-t="(\w+)"/g)].map((m) => el(m[1]));
  const sockets: { onmessage?: (m: { data: string }) => void }[] = [];
  const window: Record<string, (...a: unknown[]) => void> = {};
  const ctx = createContext({
    window, clearTimeout, setTimeout,
    navigator: { language: navLang },
    document: { documentElement: {}, getElementById: (i: string) => ids.get(i), createElement: () => el(), querySelectorAll: () => texts },
    WebSocket: class { constructor() { sockets.push(this as never); } },
  });
  runInContext(readFileSync(new URL("sensor.js", ui), "utf8"), ctx);
  window.connectElgatoStreamDeckSocket(1, "id", "ev", "{}", JSON.stringify({ payload: { settings: { sensorId: "gone" } } }));
  const all = () => [...texts.map((e) => e.textContent), ids.get("note")!.firstElementChild!.textContent, ids.get("label")!.placeholder, ids.get("warnAbove")!.placeholder, ...ids.get("sensor")!.children.map((c) => c.textContent)];
  const push = (p: object) => sockets[0].onmessage!({ data: JSON.stringify({ event: "sendToPropertyInspector", payload: { event: "sensors", sensors: [], ...p } }) });
  return { all, push };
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
