import { stat, readFile } from "node:fs/promises";
import { join } from "node:path";
import type { Sensor } from "./protocol.ts";
import { sensorName } from "./sensor-names.ts";

export type Labels = Record<string, string>;

const hwaxFile = (name: string): string => join(process.env.APPDATA ?? "", "HWAX", name);
export const defaultLabelsPath = (): string => hwaxFile("labels.json");

export const parseLabels = (text: string): Labels => {
  try {
    const o = JSON.parse(text);
    const out: Labels = {};
    if (o && typeof o === "object" && !Array.isArray(o))
      for (const [k, v] of Object.entries(o)) if (typeof v === "string" && v.trim()) out[k] = v.trim();
    return out;
  } catch {
    return {};
  }
};

export const deviceLabel = (l: Labels, category: string, device: string): string => l[`device:${category}|${device}`] ?? device;
// A user rename from labels.json wins over the (localized) daemon name.
export const sensorLabel = (l: Labels, s: Pick<Sensor, "id" | "name">, lang?: string): string => l[`sensor:${s.id}`] ?? sensorName(s.name, lang);

/** Short name for tight rows, as in the horizontal HWAX widget: the user's rename if short, else from the sensor id. */
export const sensorTag = (l: Labels, id: string): string => {
  const own = l[`sensor:${id}`];
  if (own && [...own].length <= 6) return own;
  const [head = "", , metric = ""] = id.split(".");
  if (head === "gpu" && (metric === "vram" || id.includes("mem"))) return "VRAM";
  if (head === "storage") return metric.startsWith("read") ? "RD" : metric.startsWith("write") ? "WR" : "DISK";
  if (head === "net") return metric.startsWith("rx") ? "RX" : metric.startsWith("tx") ? "TX" : "NET";
  if (head === "battery") return "BAT";
  return head.toUpperCase();
};

/** Language chosen in the HWAX UI (`ui.json`); undefined when it follows Windows. */
export const parseLang = (text: string): string | undefined => {
  try {
    const l = JSON.parse(text)?.lang;
    return l === "it" || l === "en" ? l : undefined;
  } catch {
    return undefined;
  }
};

/** A file of the HWAX UI, read again only when it changes. */
class WatchedFile<T> {
  value: T;
  private path: string;
  private parse: (text: string) => T;
  private empty: T;
  private mtime = -1;

  constructor(path: string, parse: (text: string) => T, empty: T) {
    this.path = path;
    this.parse = parse;
    this.value = this.empty = empty;
  }

  async refresh(): Promise<T> {
    try {
      const m = (await stat(this.path)).mtimeMs;
      if (m !== this.mtime) {
        this.value = this.parse(await readFile(this.path, "utf8"));
        this.mtime = m;
      }
    } catch {
      this.value = this.empty;
      this.mtime = -1;
    }
    return this.value;
  }
}

export class LabelStore extends WatchedFile<Labels> {
  constructor(path: string = defaultLabelsPath()) {
    super(path, parseLabels, {});
  }
  get labels(): Labels {
    return this.value;
  }
}

/** The Stream Deck app has no Italian, so its language says nothing: use the one of HWAX, else the one of Windows. */
export class LangStore extends WatchedFile<string | undefined> {
  constructor(path: string = hwaxFile("ui.json")) {
    super(path, parseLang, undefined);
  }
  get lang(): string {
    return this.value ?? Intl.DateTimeFormat().resolvedOptions().locale;
  }
}
