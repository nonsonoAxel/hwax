import { test } from "node:test";
import assert from "node:assert/strict";
import { compareSensors, stepId } from "../src/lib/protocol.ts";

test("sensor order: category, device, name", () => {
  const s = [
    { category: "Gpu", device: "A", name: "x" },
    { category: "Cpu", device: "B", name: "b" },
    { category: "Cpu", device: "B", name: "a" },
    { category: "Cpu", device: "A", name: "z" },
  ] as const;
  assert.deepEqual([...s].sort(compareSensors).map((x) => x.category + x.device + x.name), ["CpuAz", "CpuBa", "CpuBb", "GpuAx"]);
});

test("stepId wraps, handles ticks and unknown current", () => {
  const ids = ["a", "b", "c"];
  assert.equal(stepId(ids, "a", 1), "b");
  assert.equal(stepId(ids, "c", 1), "a");
  assert.equal(stepId(ids, "a", -1), "c");
  assert.equal(stepId(ids, "a", 4), "b");
  assert.equal(stepId(ids, "b", -5), "c");
  assert.equal(stepId(ids, undefined, 1), "a");
  assert.equal(stepId(ids, "gone", -1), "c");
  assert.equal(stepId([], "a", 1), undefined);
});
