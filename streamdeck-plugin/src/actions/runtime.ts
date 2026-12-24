// One daemon connection shared by every action of the plugin.
import streamDeck from "@elgato/streamdeck";
import { HwaxClient } from "../lib/client.ts";
import { deviceLabel, LabelStore, LangStore, sensorLabel, sensorTag } from "../lib/labels.ts";
import { CATEGORY_COLOR, compareSensors, type Sensor } from "../lib/protocol.ts";
import type { State } from "../lib/render.ts";
import { isItalian } from "../lib/sensor-names.ts";
import { forgetUnlisted, Subscriptions } from "../lib/subscription.ts";

/** A visible key or dial. */
export type View = { sensorIds: string[]; intervalMs: number; last: number; draw(force?: boolean): void };

const HISTORY = 20;
const client = new HwaxClient();
const store = new LabelStore();
const language = new LangStore();
const views = new Map<string, View>();
export const values = new Map<string, number>();
export const history = new Map<string, number[]>();
export let byId = new Map<string, Sensor>();
export const lang = (): string => language.lang;
export const labels = () => store.labels;

const subs = new Subscriptions(
  (p) => client.subscribe(p.sensors, p.intervalMs),
  75,
  (p) => {
    const keep = new Set(p.sensors);
    for (const m of [values, history]) for (const id of m.keys()) if (!keep.has(id)) m.delete(id);
  },
);

/** Undefined while readings can be shown. */
export const problem = (): State | undefined => (client.connected ? undefined : client.disabled ? "disabled" : "offline");

const paint = (v: View, force = false): void => {
  v.last = Date.now();
  v.draw(force);
};

const drawAll = (): void => views.forEach((v) => paint(v, true));

/** Registers a view that appeared or whose settings changed, and draws it. */
export const show = (id: string, v: View): void => {
  views.set(id, v);
  subs.set(id, v);
  paint(v, true);
};

export const hide = (id: string): void => {
  views.delete(id);
  subs.remove(id);
};

const refreshFiles = (): Promise<unknown> => Promise.all([store.refresh(), language.refresh()]);

/** Draws a view again if the names or the language changed in HWAX since the last look. */
export const refreshNames = async (id: string, v: View): Promise<void> => {
  const before = [store.labels, lang()];
  await refreshFiles();
  if ((store.labels !== before[0] || lang() !== before[1]) && views.get(id) === v) paint(v);
};

export const sortedSensors = () =>
  [...(client.sensors ?? [])]
    .map((s) => ({
      id: s.id,
      category: s.category,
      unit: s.unit,
      color: CATEGORY_COLOR[s.category],
      device: deviceLabel(store.labels, s.category, s.device),
      name: sensorLabel(store.labels, s, lang()),
      tag: sensorTag(store.labels, s.id),
    }))
    .sort(compareSensors);

const sensorsPayload = () => ({ event: "sensors", connected: client.connected, disabled: client.disabled, italian: isItalian(lang()), sensors: sortedSensors() });

const pushToPI = (): void => {
  if (streamDeck.ui.action) void streamDeck.ui.sendToPropertyInspector(sensorsPayload());
};

/** The settings panel asks for the sensor list. */
export const answerPI = async (ev: { payload?: { event?: string } }): Promise<void> => {
  if (ev.payload?.event !== "getSensors") return;
  await refreshFiles();
  if (!client.connected) client.reconnectNow();
  else if (!client.sensors) client.requestSensors();
  await streamDeck.ui.sendToPropertyInspector(sensorsPayload());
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
  for (const id of new Set([...views.values()].flatMap((v) => v.sensorIds))) {
    const v = vals[id];
    if (typeof v !== "number") continue;
    values.set(id, v);
    const h = history.get(id) ?? [];
    h.push(v);
    if (h.length > HISTORY) h.shift();
    history.set(id, h);
  }
  for (const v of views.values()) if (now - v.last >= v.intervalMs * 0.9) paint(v);
};

export const startClient = (): void => client.start();
