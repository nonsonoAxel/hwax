import {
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
import { sensorLabel } from "../lib/labels.ts";
import { CATEGORY_COLOR, clampInterval, DEFAULT_ACCENT, finite, stepId } from "../lib/protocol.ts";
import { renderKey, renderStrip, type Mode, type State } from "../lib/render.ts";
import { isItalian } from "../lib/sensor-names.ts";
import { answerPI, byId, hide, history, labels, lang, problem, refreshNames, show, sortedSensors, values, type View } from "./runtime.ts";

type Settings = { sensorId?: string; label?: string; mode?: Mode; accent?: string; intervalMs?: number; warnAbove?: number; critAbove?: number };
type Entry = View & {
  action: KeyAction<Settings> | DialAction<Settings>;
  settings: Settings;
  sensorId?: string;
  label: string;
  mode: Mode;
  accent?: string;
  warnAbove?: number;
  critAbove?: number;
  img: string;
};

const MODES = ["text", "bar", "graph"];
const entries = new Map<string, Entry>();

const normalize = (s: Settings): Pick<Entry, "sensorId" | "sensorIds" | "label" | "mode" | "accent" | "intervalMs" | "warnAbove" | "critAbove"> => {
  const sensorId = typeof s.sensorId === "string" && s.sensorId ? s.sensorId : undefined;
  return {
    sensorId,
    sensorIds: sensorId ? [sensorId] : [],
    label: typeof s.label === "string" ? s.label.slice(0, 32) : "",
    mode: MODES.includes(s.mode as string) ? (s.mode as Mode) : "text",
    accent: typeof s.accent === "string" && /^#[0-9a-fA-F]{6}$/.test(s.accent) ? s.accent : undefined,
    intervalMs: clampInterval(s.intervalMs ?? 1000),
    warnAbove: finite(s.warnAbove),
    critAbove: finite(s.critAbove),
  };
};

const apply = (e: Entry, s: Settings): void => {
  e.settings = s;
  Object.assign(e, normalize(s));
  show(e.action.id, e);
};

const patch = (e: Entry, p: Settings): void => {
  const s = { ...e.settings, ...p };
  void e.action.setSettings(s);
  apply(e, s);
};

const draw = (e: Entry, force = false): void => {
  const sensor = e.sensorId ? byId.get(e.sensorId) : undefined;
  const v = e.sensorId ? values.get(e.sensorId) : undefined;
  const state: State = !e.sensorId ? "no-sensor" : (problem() ?? (v === undefined ? "waiting" : "ok"));
  const input = {
    label: e.label || (sensor ? sensorLabel(labels(), sensor, lang()) : (e.sensorId ?? "")),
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
  if (force || img !== e.img) {
    e.img = img;
    void (a.isDial() ? a.setFeedback({ strip: img }) : a.setImage(img));
  }
};

const cycleMode = (id: string): void => {
  const e = entries.get(id);
  if (e) patch(e, { mode: MODES[(MODES.indexOf(e.mode) + 1) % MODES.length] as Mode });
};

@action({ UUID: "com.hwax.monitor.sensor" })
export class SensorDisplay extends SingletonAction<Settings> {
  override async onWillAppear(ev: WillAppearEvent<Settings>): Promise<void> {
    if (!ev.action.isKey() && !ev.action.isDial()) return;
    const e: Entry = { action: ev.action, settings: ev.payload.settings, ...normalize(ev.payload.settings), last: 0, img: "", draw: (force) => draw(e, force) };
    entries.set(ev.action.id, e);
    if (ev.action.isKey()) void ev.action.setTitle("");
    show(ev.action.id, e);
    await refreshNames(ev.action.id, e);
  }

  override onWillDisappear(ev: WillDisappearEvent<Settings>): void {
    entries.delete(ev.action.id);
    hide(ev.action.id);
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

  override onSendToPlugin(ev: SendToPluginEvent<{ event?: string }, Settings>): Promise<void> {
    return answerPI(ev);
  }
}
