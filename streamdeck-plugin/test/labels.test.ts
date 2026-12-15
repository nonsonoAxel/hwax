import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { deviceLabel, LabelStore, parseLabels, sensorLabel } from "../src/lib/labels.ts";

test("apply labels", () => {
  const l = parseLabels('{"device:Storage|NVMe-SSD-1":"Disco dati","sensor:x":"Temp SSD","bad":5,"e":" "}');
  assert.deepEqual(Object.keys(l), ["device:Storage|NVMe-SSD-1", "sensor:x"]);
  assert.equal(deviceLabel(l, "Storage", "NVMe-SSD-1"), "Disco dati");
  assert.equal(deviceLabel(l, "Cpu", "NVMe-SSD-1"), "NVMe-SSD-1");
  assert.equal(sensorLabel(l, { id: "x", name: "N" }), "Temp SSD");
  assert.equal(sensorLabel(l, { id: "y", name: "N" }), "N");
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
