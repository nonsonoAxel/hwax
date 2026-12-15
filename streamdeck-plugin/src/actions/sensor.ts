import streamDeck, {
  action,
  SingletonAction,
  type DidReceiveSettingsEvent,
  type KeyAction,
  type SendToPluginEvent,
  type WillAppearEvent,
  type WillDisappearEvent,
} from "@elgato/streamdeck";
import { HwaxClient } from "../lib/client.ts";
import { deviceLabel, LabelStore, sensorLabel } from "../lib/labels.ts";
import { CATEGORY_COLOR, CATEGORY_ORDER, clampInterval, DEFAULT_ACCENT, type Sensor } from "../lib/protocol.ts";
import { renderKey, type Mode, type State } from "../lib/render.ts";
import { Subscriptions } from "../lib/subscription.ts";

type Settings = { sensorId?: string; label?: string; mode?: Mode; accent?: string; intervalMs?: number };
type Entry = { action: KeyAction<Settings>; sensorId?: string; label: string; mode: Mode; accent?: string; intervalMs: number; last: number; img: string };

const HISTORY = 20;
const MODES = ["text", "bar", "graph"];
const client = new HwaxClient();
const labels = new LabelStore();
const entries = new Map<string, Entry>();
const values = new Map<string, number>();
const history = new Map<string, number[]>();
let byId = new Map<string, Sensor>();

const subs = new Subscriptions(
  (p) => client.subscribe(p.sensors, p.intervalMs),
  75,
  (p) => {
    const keep = new Set(p.sensors);
    for (const m of [values, history]) for (const id of m.keys()) if (!keep.has(id)) m.delete(id);
  },
);

const normalize = (s: Settings): Pick<Entry, "sensorId" | "label" | "mode" | "accent" | "intervalMs"> => ({
  sensorId: typeof s.sensorId === "string" && s.sensorId ? s.sensorId : undefined,
  label: typeof s.label === "string" ? s.label.slice(0, 32) : "",
  mode: MODES.includes(s.mode as string) ? (s.mode as Mode) : "text",
  accent: typeof s.accent === "string" && /^#[0-9a-fA-F]{6}$/.test(s.accent) ? s.accent : undefined,
  intervalMs: clampInterval(s.intervalMs ?? 1000),
});

const draw = (e: Entry, force = false): void => {
  const sensor = e.sensorId ? byId.get(e.sensorId) : undefined;
  const v = e.sensorId ? values.get(e.sensorId) : undefined;
  const state: State = !e.sensorId ? "no-sensor" : !client.connected ? (client.disabled ? "disabled" : "offline") : v === undefined ? "waiting" : "ok";
  const img = renderKey({
    label: e.label || (sensor ? sensorLabel(labels.labels, sensor) : (e.sensorId ?? "")),
    value: v,
    unit: sensor?.unit,
    min: sensor?.min_expected,
    max: sensor?.max_expected,
    history: e.sensorId ? history.get(e.sensorId) : undefined,
    mode: e.mode,
    accent: e.accent ?? (sensor ? CATEGORY_COLOR[sensor.category] : DEFAULT_ACCENT),
    state,
  });
  e.last = Date.now();
  if (force || img !== e.img) {
    e.img = img;
    void e.action.setImage(img);
  }
};

const drawAll = (): void => entries.forEach((e) => draw(e, true));

const sensorsPayload = () => ({
  event: "sensors",
  connected: client.connected,
  disabled: client.disabled,
  sensors: [...(client.sensors ?? [])]
    .map((s) => ({
      id: s.id,
      category: s.category,
      color: CATEGORY_COLOR[s.category],
      device: deviceLabel(labels.labels, s.category, s.device),
      name: sensorLabel(labels.labels, s),
    }))
    .sort(
      (a, b) =>
        CATEGORY_ORDER.indexOf(a.category) - CATEGORY_ORDER.indexOf(b.category) || a.device.localeCompare(b.device) || a.name.localeCompare(b.name),
    ),
});

const pushToPI = (): void => {
  if (streamDeck.ui.action) void streamDeck.ui.sendToPropertyInspector(sensorsPayload());
};

client.onState = (c) => {
  streamDeck.logger.info(c ? "daemon connected" : client.disabled ? "external access disabled in HWAX" : "daemon disconnected");
  if (c) subs.resetSent();
  drawAll();
  pushToPI();
};
client.onSensors = (list) => {
  byId = new Map(list.map((s) => [s.id, s]));
  void labels.refresh().then(() => {
    drawAll();
    pushToPI();
  });
};
client.onTick = (vals) => {
  const now = Date.now();
  const seen = new Set<string>();
  for (const e of entries.values()) {
    const id = e.sensorId;
    if (!id || seen.has(id)) continue;
    seen.add(id);
    const v = vals[id];
    if (typeof v !== "number") continue;
    values.set(id, v);
    const h = history.get(id) ?? [];
    h.push(v);
    if (h.length > HISTORY) h.shift();
    history.set(id, h);
  }
  for (const e of entries.values()) if (now - e.last >= e.intervalMs * 0.9) draw(e);
};

@action({ UUID: "com.hwax.monitor.sensor" })
export class SensorDisplay extends SingletonAction<Settings> {
  override async onWillAppear(ev: WillAppearEvent<Settings>): Promise<void> {
    if (!ev.action.isKey()) return;
    const e: Entry = { action: ev.action, ...normalize(ev.payload.settings), last: 0, img: "" };
    entries.set(ev.action.id, e);
    subs.set(ev.action.id, e);
    void ev.action.setTitle("");
    draw(e, true);
    const before = labels.labels;
    await labels.refresh();
    if (labels.labels !== before && entries.get(ev.action.id) === e) draw(e);
  }

  override onWillDisappear(ev: WillDisappearEvent<Settings>): void {
    entries.delete(ev.action.id);
    subs.remove(ev.action.id);
  }

  override onDidReceiveSettings(ev: DidReceiveSettingsEvent<Settings>): void {
    const e = entries.get(ev.action.id);
    if (!e) return;
    Object.assign(e, normalize(ev.payload.settings));
    subs.set(ev.action.id, e);
    draw(e, true);
  }

  override async onSendToPlugin(ev: SendToPluginEvent<{ event?: string }, Settings>): Promise<void> {
    if (ev.payload?.event !== "getSensors") return;
    await labels.refresh();
    if (!client.connected) client.reconnectNow();
    else if (!client.sensors) client.requestSensors();
    await streamDeck.ui.sendToPropertyInspector(sensorsPayload());
  }
}

export const startClient = (): void => client.start();
