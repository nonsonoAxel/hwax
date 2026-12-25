import { clampInterval } from "./protocol.ts";

export type KeyInfo = { sensorIds: string[]; intervalMs: number };
export type Plan = { sensors: string[]; intervalMs: number };

export const plan = (keys: Iterable<KeyInfo>): Plan => {
  const ids = new Set<string>();
  let min = Infinity;
  for (const k of keys) {
    if (!k.sensorIds.length) continue;
    for (const id of k.sensorIds) ids.add(id);
    min = Math.min(min, clampInterval(k.intervalMs));
  }
  return { sensors: [...ids].sort(), intervalMs: ids.size ? min : 1000 };
};

/** Drops the readings of sensors the daemon no longer lists, so keys do not show a frozen value. */
export const forgetUnlisted = (listed: { has(id: string): boolean }, ...readings: Map<string, unknown>[]): void => {
  for (const m of readings) for (const id of m.keys()) if (!listed.has(id)) m.delete(id);
};

export class Subscriptions {
  private keys = new Map<string, KeyInfo>();
  private last?: Plan;
  private timer?: ReturnType<typeof setTimeout>;

  private send: (p: Plan) => void;
  private delayMs: number;
  private onPlan?: (p: Plan) => void;

  constructor(send: (p: Plan) => void, delayMs = 75, onPlan?: (p: Plan) => void) {
    this.send = send;
    this.delayMs = delayMs;
    this.onPlan = onPlan;
  }

  set(key: string, info: KeyInfo): void {
    this.keys.set(key, info);
    this.dirty();
  }

  remove(key: string): void {
    if (this.keys.delete(key)) this.dirty();
  }

  get size(): number {
    return this.keys.size;
  }

  // After a reconnect: send the next plan even if unchanged, including "nothing" (the client replays the old one).
  resetSent(): void {
    if (this.last) this.last = { sensors: this.last.sensors, intervalMs: -1 };
  }

  flush(): void {
    clearTimeout(this.timer);
    this.timer = undefined;
    const p = plan(this.keys.values());
    this.onPlan?.(p);
    const l = this.last;
    if (l && l.intervalMs === p.intervalMs && l.sensors.length === p.sensors.length && l.sensors.every((s, i) => s === p.sensors[i])) return;
    if (!l && !p.sensors.length) return;
    this.last = p;
    this.send(p);
  }

  private dirty(): void {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => this.flush(), this.delayMs);
  }
}
