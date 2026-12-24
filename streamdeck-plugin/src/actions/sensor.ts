import streamDeck, {
  action,
  SingletonAction,
  type DialAction,
  type DialDownEvent,
  type DialRotateEvent,
  type DidReceiveSettingsEvent,
  type KeyAction,
  type SendToPluginEvent,
  type TouchTapEvent,
  type WillAppearEvent,
  type WillDisappearEvent,
} from "@elgato/streamdeck";
import { HwaxClient } from "../lib/client.ts";
import { deviceLabel, LabelStore, LangStore, sensorLabel } from "../lib/labels.ts";
import { CATEGORY_COLOR, clampInterval, compareSensors, DEFAULT_ACCENT, stepId, type Sensor } from "../lib/protocol.ts";
import { renderKey, renderStrip, type Mode, type State } from "../lib/render.ts";
import { isItalian } from "../lib/sensor-names.ts";
import { forgetUnlisted, Subscriptions } from "../lib/subscription.ts";

type Settings = { sensorId?: string; label?: string; mode?: Mode; accent?: string; intervalMs?: number; warnAbove?: number; critAbove?: number };
type Entry = {
  action: KeyAction<Settings> | DialAction<Settings>;
  settings: Settings;
  sensorId?: string;
  label: string;
  mode: Mode;
  accent?: string;
  intervalMs: number;
  warnAbove?: number;
  critAbove?: number;
  last: number;
  img: string;
};

const HISTORY = 20;
const MODES = ["text", "bar", "graph"];
const client = new HwaxClient();
const labels = new LabelStore();
const language = new LangStore();
const entries = new Map<string, Entry>();
const values = new Map<string, number>();
const history = new Map<string, number[]>();
let byId = new Map<string, Sensor>();
const lang = (): string => language.lang;
const refreshFiles = (): Promise<unknown> => Promise.all([labels.refresh(), language.refresh()]);

const subs = new Subscriptions(
  (p) => client.subscribe(p.sensors, p.intervalMs),
  75,
  (p) => {
    const keep = new Set(p.sensors);
    for (const m of [values, history]) for (const id of m.keys()) if (!keep.has(id)) m.delete(id);
  },
);

const num = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) ? v : undefined);

const normalize = (s: Settings): Pick<Entry, "sensorId" | "label" | "mode" | "accent" | "intervalMs" | "warnAbove" | "critAbove"> => ({
  sensorId: typeof s.sensorId === "string" && s.sensorId ? s.sensorId : undefined,
  label: typeof s.label === "string" ? s.label.slice(0, 32) : "",
  mode: MODES.includes(s.mode as string) ? (s.mode as Mode) : "text",
  accent: typeof s.accent === "string" && /^#[0-9a-fA-F]{6}$/.test(s.accent) ? s.accent : undefined,
  intervalMs: clampInterval(s.intervalMs ?? 1000),
  warnAbove: num(s.warnAbove),
  critAbove: num(s.critAbove),
});

const apply = (e: Entry, s: Settings): void => {
  e.settings = s;
  Object.assign(e, normalize(s));
  subs.set(e.action.id, e);
  draw(e, true);
};

const patch = (e: Entry, p: Settings): void => {
  const s = { ...e.settings, ...p };
  void e.action.setSettings(s);
  apply(e, s);
};

const draw = (e: Entry, force = false): void => {
  const sensor = e.sensorId ? byId.get(e.sensorId) : undefined;
  const v = e.sensorId ? values.get(e.sensorId) : undefined;
  const state: State = !e.sensorId ? "no-sensor" : !client.connected ? (client.disabled ? "disabled" : "offline") : v === undefined ? "waiting" : "ok";
  const input = {
    label: e.label || (sensor ? sensorLabel(labels.labels, sensor, lang()) : (e.sensorId ?? "")),
    value: v,
    unit: sensor?.unit,
    min: sensor?.min_expected,
    max: sensor?.max_expected,
    history: e.sensorId ? history.get(e.sensorId) : undefined,
    mode: e.mode,
    accent: e.accent ?? (sensor ? CATEGORY_COLOR[sensor.category] : DEFAULT_ACCENT),
    state,
    warn: e.warnAbove,
    crit: e.critAbove,
    italian: isItalian(lang()),
  };
  const a = e.action;
  const img = a.isDial() ? renderStrip(input) : renderKey(input);
  e.last = Date.now();
  if (force || img !== e.img) {
    e.img = img;
    void (a.isDial() ? a.setFeedback({ strip: img }) : a.setImage(img));
  }
};

const drawAll = (): void => entries.forEach((e) => draw(e, true));

const sortedSensors = () =>
  [...(client.sensors ?? [])]
    .map((s) => ({
      id: s.id,
      category: s.category,
      unit: s.unit,
      color: CATEGORY_COLOR[s.category],
      device: deviceLabel(labels.labels, s.category, s.device),
      name: sensorLabel(labels.labels, s, lang()),
    }))
    .sort(compareSensors);

const sensorsPayload = () => ({ event: "sensors", connected: client.connected, disabled: client.disabled, italian: isItalian(lang()), sensors: sortedSensors() });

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
  forgetUnlisted(byId, values, history);
  void refreshFiles().then(() => {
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

const cycleMode = (id: string): void => {
  const e = entries.get(id);
  if (e) patch(e, { mode: MODES[(MODES.indexOf(e.mode) + 1) % MODES.length] as Mode });
};

@action({ UUID: "com.hwax.monitor.sensor" })
export class SensorDisplay extends SingletonAction<Settings> {
  override async onWillAppear(ev: WillAppearEvent<Settings>): Promise<void> {
    if (!ev.action.isKey() && !ev.action.isDial()) return;
    const e: Entry = { action: ev.action, settings: ev.payload.settings, ...normalize(ev.payload.settings), last: 0, img: "" };
    entries.set(ev.action.id, e);
    subs.set(ev.action.id, e);
    if (ev.action.isKey()) void ev.action.setTitle("");
    draw(e, true);
    const before = [labels.labels, lang()];
    await refreshFiles();
    if ((labels.labels !== before[0] || lang() !== before[1]) && entries.get(ev.action.id) === e) draw(e);
  }

  override onWillDisappear(ev: WillDisappearEvent<Settings>): void {
    entries.delete(ev.action.id);
    subs.remove(ev.action.id);
  }

  override onDidReceiveSettings(ev: DidReceiveSettingsEvent<Settings>): void {
    const e = entries.get(ev.action.id);
    if (e) apply(e, ev.payload.settings);
  }

  override onDialRotate(ev: DialRotateEvent<Settings>): void {
    const e = entries.get(ev.action.id);
    const id = e && stepId(sortedSensors().map((s) => s.id), e.sensorId, ev.payload.ticks);
    // Label and thresholds belong to the previous sensor (other unit): drop them.
    if (e && id) patch(e, { sensorId: id, label: undefined, warnAbove: undefined, critAbove: undefined });
  }

  override onDialDown(ev: DialDownEvent<Settings>): void {
    cycleMode(ev.action.id);
  }

  override onTouchTap(ev: TouchTapEvent<Settings>): void {
    cycleMode(ev.action.id);
  }

  override async onSendToPlugin(ev: SendToPluginEvent<{ event?: string }, Settings>): Promise<void> {
    if (ev.payload?.event !== "getSensors") return;
    await refreshFiles();
    if (!client.connected) client.reconnectNow();
    else if (!client.sensors) client.requestSensors();
    await streamDeck.ui.sendToPropertyInspector(sensorsPayload());
  }
}

export const startClient = (): void => client.start();
