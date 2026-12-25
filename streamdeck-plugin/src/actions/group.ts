import { action, SingletonAction, type DidReceiveSettingsEvent, type KeyAction, type SendToPluginEvent, type WillAppearEvent, type WillDisappearEvent } from "@elgato/streamdeck";
import { groupInterval, groupRows, type GroupSettings, type Row } from "../lib/group.ts";
import { sensorTag } from "../lib/labels.ts";
import { CATEGORY_COLOR } from "../lib/protocol.ts";
import { renderGroupKey, type State } from "../lib/render.ts";
import { isItalian } from "../lib/sensor-names.ts";
import { answerPI, byId, hide, labels, lang, problem, refreshNames, show, values, type View } from "./runtime.ts";

type Entry = View & { action: KeyAction<GroupSettings>; rows: Row[]; img: string };

const entries = new Map<string, Entry>();

const normalize = (s: GroupSettings): Pick<Entry, "rows" | "sensorIds" | "intervalMs"> => {
  const rows = groupRows(s);
  return { rows, sensorIds: rows.map((r) => r.sensorId!), intervalMs: groupInterval(s) };
};

const draw = (e: Entry, force = false): void => {
  const state: State = !e.rows.length ? "no-sensor" : (problem() ?? "ok");
  const rows = e.rows.map((r) => {
    const s = byId.get(r.sensorId!);
    return { label: r.label || sensorTag(labels(), r.sensorId!), value: values.get(r.sensorId!), unit: s?.unit, accent: s && CATEGORY_COLOR[s.category], warn: r.warnAbove, crit: r.critAbove };
  });
  const img = renderGroupKey(rows, state, isItalian(lang()));
  if (force || img !== e.img) {
    e.img = img;
    void e.action.setImage(img);
  }
};

@action({ UUID: "com.hwax.monitor.group" })
export class SensorGroup extends SingletonAction<GroupSettings> {
  override async onWillAppear(ev: WillAppearEvent<GroupSettings>): Promise<void> {
    if (!ev.action.isKey()) return;
    const e: Entry = { action: ev.action, ...normalize(ev.payload.settings), last: 0, img: "", draw: (force) => draw(e, force) };
    entries.set(ev.action.id, e);
    void ev.action.setTitle("");
    show(ev.action.id, e);
    await refreshNames(ev.action.id, e);
  }

  override onWillDisappear(ev: WillDisappearEvent<GroupSettings>): void {
    entries.delete(ev.action.id);
    hide(ev.action.id);
  }

  override onDidReceiveSettings(ev: DidReceiveSettingsEvent<GroupSettings>): void {
    const e = entries.get(ev.action.id);
    if (e) show(ev.action.id, Object.assign(e, normalize(ev.payload.settings)));
  }

  override onSendToPlugin(ev: SendToPluginEvent<{ event?: string }, GroupSettings>): Promise<void> {
    return answerPI(ev);
  }
}
