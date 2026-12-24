import type { Sensor } from "./protocol.ts";

export const DEFAULT_URL = "ws://127.0.0.1:17321/ws";
const MIN_DELAY = 500;
const MAX_DELAY = 30000;
/** Close code the daemon sends while "external access" is off in the HWAX settings. */
export const CLOSE_ACCESS_DISABLED = 4003;

export class HwaxClient {
  connected = false;
  /** Refused by the daemon: external access disabled in HWAX. Cleared on the next successful open. */
  disabled = false;
  sensors: Sensor[] | null = null;
  onTick?: (values: Record<string, number>, tsMs: number) => void;
  onSensors?: (sensors: Sensor[]) => void;
  onState?: (connected: boolean) => void;
  private ws?: WebSocket;
  private timer?: ReturnType<typeof setTimeout>;
  private delay = MIN_DELAY;
  private running = false;
  private sub?: { sensors: string[]; intervalMs: number };

  private url: string;
  constructor(url: string = DEFAULT_URL) {
    this.url = url;
  }

  start(): void {
    if (this.running) return;
    this.running = true;
    this.connect();
  }

  stop(): void {
    this.running = false;
    clearTimeout(this.timer);
    this.timer = undefined;
    const ws = this.ws;
    this.ws = undefined;
    ws?.close();
    this.setConnected(false);
  }

  reconnectNow(): void {
    if (!this.running || this.connected || this.ws) return;
    clearTimeout(this.timer);
    this.timer = undefined;
    this.connect();
  }

  subscribe(sensors: string[], intervalMs: number): void {
    this.sub = { sensors, intervalMs };
    this.sendSub();
  }

  requestSensors(): void {
    this.send({ op: "sensors.list" });
  }

  private send(msg: object): void {
    if (this.connected && this.ws) this.ws.send(JSON.stringify(msg));
  }

  private sendSub(): void {
    if (this.sub) this.send({ op: "subscribe", interval_ms: this.sub.intervalMs, sensors: this.sub.sensors });
  }

  private setConnected(v: boolean): void {
    if (this.connected === v) return;
    this.connected = v;
    this.onState?.(v);
  }

  private connect(): void {
    let ws: WebSocket;
    try {
      ws = new WebSocket(this.url);
    } catch {
      this.schedule();
      return;
    }
    this.ws = ws;
    ws.onopen = () => {
      if (this.ws !== ws) return;
      this.delay = MIN_DELAY;
      this.disabled = false;
      this.setConnected(true);
      this.requestSensors();
      this.sendSub();
    };
    ws.onmessage = (ev) => {
      if (this.ws !== ws) return;
      let m: any;
      try {
        m = JSON.parse(String(ev.data));
      } catch {
        return;
      }
      if (m.op === "tick") this.onTick?.(m.values ?? {}, m.ts_ms ?? 0);
      else if (m.op === "sensors.list.result" && Array.isArray(m.sensors)) {
        this.sensors = m.sensors;
        this.onSensors?.(m.sensors);
        // A hardware refresh drops vanished sensors from subscriptions: ask again, they may be back.
        this.sendSub();
      }
    };
    ws.onerror = () => {};
    ws.onclose = (ev) => {
      if (this.ws !== ws) return;
      this.ws = undefined;
      const disabled = ev.code === CLOSE_ACCESS_DISABLED;
      if (disabled) this.delay = MAX_DELAY;
      if (disabled !== this.disabled) {
        this.disabled = disabled;
        if (!this.connected) this.onState?.(false);
      }
      this.setConnected(false);
      if (this.running) this.schedule();
    };
  }

  private schedule(): void {
    if (!this.running || this.timer) return;
    this.timer = setTimeout(() => {
      this.timer = undefined;
      this.connect();
    }, this.delay);
    this.delay = Math.min(this.delay * 2, MAX_DELAY);
  }
}
