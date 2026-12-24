import { test } from "node:test";
import assert from "node:assert/strict";
import { groupInterval, groupRows } from "../src/lib/group.ts";
import { renderGroupKey, renderGroupSvg, type GroupRow } from "../src/lib/render.ts";

const cpu: GroupRow = { label: "CPU", value: 61, unit: "Celsius", accent: "#4FA3FF", warn: 75, crit: 86 };
const gpu: GroupRow = { label: "GPU", value: 212, unit: "Watt", accent: "#7BD88F" };
const texts = (svg: string) => [...svg.matchAll(/<text x="([\d.]+)" y="([\d.]+)"[^>]*font-size="([\d.]+)"[^>]*text-anchor="(\w+)">(.*?)<\/text>/g)].map((m) => ({ x: +m[1]!, y: +m[2]!, fs: +m[3]!, anchor: m[4], body: m[5]!.replace(/<[^>]+>/g, "") }));

test("saved rows: gaps and junk are skipped, at most four", () => {
  assert.deepEqual(groupRows({}), []);
  assert.deepEqual(groupRows({ rows: "x" as never }), []);
  assert.deepEqual(groupRows({ rows: [{}, null as never, { sensorId: 5 as never }, { sensorId: "a", label: " Chip ", warnAbove: "80" as never, critAbove: 90 }, { sensorId: "b" }] }), [{ sensorId: "a", label: "Chip", warnAbove: undefined, critAbove: 90 }]);
  assert.equal(groupInterval({}), 1000);
  assert.equal(groupInterval({ intervalMs: 1 }), 250);
});

test("one to four rows stay inside the key and do not overlap", () => {
  const wide: GroupRow = { label: "Motherboard fan", value: 112.44 * 1024, unit: "Kbps" };
  for (const rows of [[wide], [cpu, wide], [cpu, gpu, wide], [cpu, wide, gpu, wide]]) {
    const t = texts(renderGroupSvg(rows, "ok"));
    assert.equal(t.length, rows.length * 2);
    rows.forEach((_, i) => {
      const [label, val] = [t[i * 2]!, t[i * 2 + 1]!];
      const h = 144 / rows.length;
      for (const e of [label, val]) assert.ok(e.y - e.fs * 0.75 >= i * h && e.y <= (i + 1) * h, `row ${i} of ${rows.length}: ${JSON.stringify(e)}`);
      if (rows.length < 3) assert.ok(label.y < val.y - val.fs * 0.7);
      // Same line: the label ends before the value starts (0.55 and 0.6 em per character, as in the renderer).
      else assert.ok(label.x + [...label.body].length * label.fs * 0.55 <= val.x - val.fs * 0.6 * (val.body.length - 2.5), `${label.body} / ${val.body}`);
    });
  }
});

test("each row has its own colour and thresholds", () => {
  const svg = renderGroupSvg([{ ...cpu, value: 80 }, gpu, { ...cpu, value: 90 }, { label: "<b>", unit: "Celsius" }], "ok");
  assert.ok(svg.includes("#FFB020") && svg.includes("#FF4D4F") && svg.includes("#7BD88F") && !svg.includes("#4FA3FF"));
  assert.ok(svg.includes("&lt;b&gt;") && svg.includes("—"));
});

test("a missing value leaves room for its dash", () => {
  const [, , , , label, dash] = texts(renderGroupSvg([cpu, gpu, { label: "Motherboard", unit: "Celsius" }], "ok"));
  assert.equal(dash!.body, "—");
  assert.ok(label!.x + [...label!.body].length * label!.fs * 0.55 <= dash!.x - dash!.fs);
});

test("states replace the rows", () => {
  assert.ok(renderGroupSvg([], "no-sensor").includes("Select"));
  assert.ok(renderGroupSvg([cpu], "offline").includes("HWAX offline") && !renderGroupSvg([cpu], "offline").includes("CPU"));
  assert.ok(renderGroupSvg([cpu], "disabled", true).includes("disattivato"));
  assert.match(renderGroupKey([cpu], "ok"), /^data:image\/svg\+xml;charset=utf8,%3Csvg/);
});
