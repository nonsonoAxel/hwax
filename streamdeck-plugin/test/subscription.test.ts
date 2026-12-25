import { test } from "node:test";
import assert from "node:assert/strict";
import { forgetUnlisted, plan, Subscriptions, type Plan } from "../src/lib/subscription.ts";

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

test("plan dedupes, min interval, empty", () => {
  assert.deepEqual(plan([]), { sensors: [], intervalMs: 1000 });
  assert.deepEqual(plan([{ sensorIds: ["b"], intervalMs: 2000 }, { sensorIds: ["a"], intervalMs: 500 }, { sensorIds: ["a"], intervalMs: 5000 }, { sensorIds: [], intervalMs: 250 }]), { sensors: ["a", "b"], intervalMs: 500 });
  assert.equal(plan([{ sensorIds: ["a"], intervalMs: 10 }]).intervalMs, 250);
  assert.deepEqual(plan([{ sensorIds: ["c", "a"], intervalMs: 2000 }, { sensorIds: ["a"], intervalMs: 5000 }]), { sensors: ["a", "c"], intervalMs: 2000 });
});

test("debounce, no duplicate sends, empty on none visible", async () => {
  const sent: Plan[] = [];
  const s = new Subscriptions((p) => sent.push(p), 10);
  s.set("k1", { sensorIds: ["a"], intervalMs: 1000 });
  s.set("k2", { sensorIds: ["b"], intervalMs: 1000 });
  await wait(40);
  assert.equal(sent.length, 1);
  assert.deepEqual(sent[0], { sensors: ["a", "b"], intervalMs: 1000 });
  s.set("k1", { sensorIds: ["a"], intervalMs: 1000 });
  await wait(40);
  assert.equal(sent.length, 1);
  s.remove("k1");
  s.remove("k2");
  await wait(40);
  assert.equal(sent.length, 2);
  assert.deepEqual(sent[1], { sensors: [], intervalMs: 1000 });
});

test("resetSent forces resend", async () => {
  const sent: Plan[] = [];
  const s = new Subscriptions((p) => sent.push(p), 5);
  s.set("k", { sensorIds: ["a"], intervalMs: 500 });
  await wait(30);
  s.resetSent();
  s.flush();
  assert.equal(sent.length, 2);
});

test("removing the last key after a reconnect still unsubscribes", () => {
  const sent: Plan[] = [];
  const s = new Subscriptions((p) => sent.push(p), 1000);
  s.set("k", { sensorIds: ["a"], intervalMs: 500 });
  s.flush();
  s.resetSent(); // reconnect: the client replays the last subscription itself
  s.remove("k");
  s.flush();
  assert.deepEqual(sent.at(-1), { sensors: [], intervalMs: 1000 });
});

test("readings of sensors that left the list are forgotten", () => {
  const values = new Map([["a", 1], ["gone", 2]]);
  const history = new Map([["gone", [2]]]);
  forgetUnlisted(new Set(["a"]), values, history);
  assert.deepEqual([...values], [["a", 1]]);
  assert.equal(history.size, 0);
});
