import { test } from "node:test";
import assert from "node:assert/strict";
import { alertColor, rawLimit, escapeXml, formatValue, fraction, renderGroupSvg, renderKey, renderStrip, renderSvg, sparkline, truncate } from "../src/lib/render.ts";

const base = { label: "CPU", value: 42, unit: "Percent" as const, min: 0, max: 100, accent: "#4FA3FF" };

test("formatValue", () => {
  assert.equal(formatValue(41.6, "Percent"), "42%");
  assert.equal(formatValue(58.2, "Celsius"), "58°C");
  assert.equal(formatValue(4500, "Mhz"), "4.50 GHz");
  assert.equal(formatValue(800, "Mhz"), "800 MHz");
  assert.equal(formatValue(5.46, "Watt"), "5.5 W");
  assert.equal(formatValue(65.4, "Watt"), "65 W");
  assert.equal(formatValue(1.2345, "Volt"), "1.234 V");
  assert.equal(formatValue(1234.6, "Rpm"), "1235 RPM");
  assert.equal(formatValue(2048, "Megabyte"), "2.0 GB");
  assert.equal(formatValue(512, "Megabyte"), "512 MB");
  assert.equal(formatValue(12.34, "Gigabyte"), "12.3 GB");
  assert.equal(formatValue(300, "Kbps"), "300 KB/s");
  assert.equal(formatValue(2048, "Kbps"), "2.0 MB/s");
  assert.equal(formatValue(3.14, "Mbps"), "3.1 MB/s");
  assert.equal(formatValue(1234.4, "Hour"), "1234 h");
  assert.equal(formatValue(5, "Count"), "5");
  assert.equal(formatValue(undefined, "Percent"), "—");
});

test("fraction clamps", () => {
  assert.equal(fraction(150, 0, 100), 1);
  assert.equal(fraction(-5, 0, 100), 0);
  assert.equal(fraction(25, 0, 100), 0.25);
  assert.equal(fraction(5, 10, 10), 0);
});

test("xml escaping and truncation", () => {
  assert.equal(escapeXml(`<a&"b'>`), "&lt;a&amp;&quot;b&apos;&gt;");
  const svg = renderSvg({ ...base, label: "<script>&" });
  assert.ok(!svg.includes("<script>") && svg.includes("&lt;script&gt;&amp;"));
  const t = truncate("Un'etichetta molto lunga davvero", 128, 20);
  assert.ok(t.endsWith("…") && t.length < 14);
  assert.equal(truncate("CPU", 128, 20), "CPU");
});

test("accent is sanitized", () => {
  assert.ok(!renderSvg({ ...base, accent: '"/><script/>' }).includes("script"));
});

test("modes", () => {
  assert.ok(!renderSvg({ ...base, mode: "text" }).includes("<rect x=\"12\""));
  const bar = renderSvg({ ...base, mode: "bar" });
  assert.ok(bar.includes('width="50"'));
  assert.ok(renderSvg({ ...base, mode: "bar", value: 500 }).includes('width="120" height="14" rx="3" fill="#4FA3FF"'));
  const g = renderSvg({ ...base, mode: "graph", history: [10, 20, 30, 40] });
  assert.ok(g.includes("<polyline") && g.includes("<polygon"));
});

test("sparkline with <2 points / range expansion", () => {
  assert.equal(sparkline([], 0, 100, 0, 0, 100, 50), null);
  assert.equal(sparkline([5], 0, 100, 0, 0, 100, 50), null);
  assert.ok(!renderSvg({ ...base, mode: "graph", history: [5] }).includes("<polyline"));
  const s = sparkline([0, 200], 0, 100, 0, 0, 100, 50)!;
  assert.ok(s.line.startsWith("0.0,50.0") && s.line.endsWith("100.0,0.0"));
});

test("states", () => {
  assert.ok(renderSvg({ state: "no-sensor" }).includes("Select"));
  assert.ok(renderSvg({ state: "no-sensor", italian: true }).includes("Seleziona"));
  const off = renderSvg({ ...base, state: "offline" });
  assert.ok(off.includes("HWAX offline") && off.includes('opacity="0.5"'));
  assert.ok(renderSvg({ ...base, state: "waiting" }).includes("—"));
});

test("data uri", () => {
  const u = renderKey(base);
  assert.ok(u.startsWith("data:image/svg+xml;charset=utf8,"));
  assert.ok(decodeURIComponent(u.slice(33)).includes('width="144"'));
});

test("disabled state", () => {
  assert.match(renderSvg({ label: "CPU", state: "disabled" }), /turned off/);
  const s = renderSvg({ label: "CPU", state: "disabled", italian: true });
  assert.match(s, /Accesso/);
  assert.match(s, /disattivato/);
});

test("alert thresholds", () => {
  assert.equal(alertColor(50, 60, 90), undefined);
  assert.equal(alertColor(60, 60, 90), "#FFB020");
  assert.equal(alertColor(95, 60, 90), "#FF4D4F");
  assert.equal(alertColor(95, undefined, 90), "#FF4D4F");
  assert.equal(alertColor(95), undefined);
  assert.equal(alertColor(undefined, 0, 0), undefined);
});

test("thresholds are in the unit shown on the key", () => {
  assert.equal(alertColor(7.2 * 1024, 12, 16, "Megabyte"), undefined);
  assert.equal(alertColor(12.5 * 1024, 12, 16, "Megabyte"), "#FFB020");
  assert.equal(alertColor(16 * 1024, 12, 16, "Megabyte"), "#FF4D4F");
  assert.equal(alertColor(7.2 * 1024, 12288, 16384, "Megabyte"), undefined); // saved in MB by an earlier version
  assert.equal(alertColor(13000, 12288, 16384, "Megabyte"), "#FFB020");
  assert.deepEqual([rawLimit(5.2, "Mhz"), rawLimit(5200, "Mhz")], [5200, 5200]);
  assert.deepEqual([rawLimit(50, "Kbps"), rawLimit(51200, "Kbps")], [51200, 51200]);
  assert.deepEqual([rawLimit(80, "Celsius"), rawLimit(12, "Gigabyte"), rawLimit(undefined, "Mhz")], [80, 12, undefined]);
  const vram = { ...base, value: 7.2 * 1024, unit: "Megabyte" as const, mode: "bar" as const, warn: 12, crit: 16 };
  assert.ok(!/#FF4D4F|#FFB020/.test(renderSvg(vram)));
  assert.ok(!/#FF4D4F|#FFB020/.test(renderGroupSvg([vram], "ok")));
});

test("threshold colours on the key", () => {
  assert.ok(renderSvg({ ...base, mode: "bar", warn: 40 }).includes('fill="#FFB020"'));
  assert.ok(renderSvg({ ...base, crit: 40, warn: 10 }).includes('fill="#FF4D4F"'));
  assert.ok(!renderSvg({ ...base, warn: 40, state: "waiting" }).includes("#FFB020"));
});

test("strip is 200x100 and renders every mode", () => {
  for (const mode of ["text", "bar", "graph"] as const) {
    const s = renderSvg({ ...base, mode, history: [10, 20, 30], strip: true });
    assert.ok(s.includes('width="200" height="100"') && s.includes("42"));
  }
  const u = renderStrip(base);
  assert.ok(u.startsWith("data:image/svg+xml;base64,"));
  assert.ok(Buffer.from(u.slice(26), "base64").toString().includes('viewBox="0 0 200 100"'));
});
