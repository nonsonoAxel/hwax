import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { deviceLabel, LabelStore, LangStore, parseLabels, parseLang, sensorLabel, sensorTag } from "../src/lib/labels.ts";

test("apply labels", () => {
  const l = parseLabels('{"device:Storage|NVMe-SSD-1":"Disco dati","sensor:x":"Temp SSD","bad":5,"e":" "}');
  assert.deepEqual(Object.keys(l), ["device:Storage|NVMe-SSD-1", "sensor:x"]);
  assert.equal(deviceLabel(l, "Storage", "NVMe-SSD-1"), "Disco dati");
  assert.equal(deviceLabel(l, "Cpu", "NVMe-SSD-1"), "NVMe-SSD-1");
  assert.equal(sensorLabel(l, { id: "x", name: "N" }), "Temp SSD");
  assert.equal(sensorLabel(l, { id: "y", name: "N" }), "N");
});

test("short tags match the ones of the HWAX widget", () => {
  const want = { "cpu.0.load.total": "CPU", "gpu.0.load.core": "GPU", "gpu.0.vram.used_mb": "VRAM", "gpu.0.temp.mem": "VRAM", "ram.0.used_mb": "RAM", "storage.0.read_mbps": "RD", "storage.0.write_mbps": "WR", "storage.0.temp": "DISK", "net.1.rx_kbps": "RX", "net.1.tx_kbps": "TX", "fan.0.rpm": "FAN", "battery.0.charge": "BAT", "mb.0.temp": "MB" };
  for (const [id, tag] of Object.entries(want)) assert.equal(sensorTag({}, id), tag, id);
  assert.equal(sensorTag({ "sensor:cpu.0.load.total": "Cores" }, "cpu.0.load.total"), "Cores");
  assert.equal(sensorTag({ "sensor:cpu.0.load.total": "My CPU load" }, "cpu.0.load.total"), "CPU");
});

test("invalid / missing file tolerated, re-read on change", async () => {
  assert.deepEqual(parseLabels("not json"), {});
  assert.deepEqual(parseLabels("[1]"), {});
  const dir = mkdtempSync(join(tmpdir(), "hwax-"));
  const f = join(dir, "labels.json");
  const st = new LabelStore(f);
  assert.deepEqual(await st.refresh(), {});
  writeFileSync(f, '{"sensor:a":"A"}');
  assert.equal((await st.refresh())["sensor:a"], "A");
  writeFileSync(f, '{"sensor:a":"B"}', { flag: "w" });
  const t = new Date(Date.now() + 5000);
  (await import("node:fs")).utimesSync(f, t, t);
  assert.equal((await st.refresh())["sensor:a"], "B");
  writeFileSync(f, "garbage");
  (await import("node:fs")).utimesSync(f, new Date(Date.now() + 9000), new Date(Date.now() + 9000));
  assert.deepEqual(await st.refresh(), {});
});

test("language comes from the HWAX UI, else from Windows", async () => {
  assert.equal(parseLang('{"lang":"it"}'), "it");
  for (const t of ['{"lang":"auto"}', '{"lang":5}', "{}", "null", "nope"]) assert.equal(parseLang(t), undefined);
  const f = join(mkdtempSync(join(tmpdir(), "hwax-")), "ui.json");
  const st = new LangStore(f);
  await st.refresh();
  assert.equal(st.lang, Intl.DateTimeFormat().resolvedOptions().locale);
  writeFileSync(f, '{"theme":"dark","lang":"it"}');
  await st.refresh();
  assert.equal(st.lang, "it");
});
