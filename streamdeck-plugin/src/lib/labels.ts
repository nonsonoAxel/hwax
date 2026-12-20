import { stat, readFile } from "node:fs/promises";
import { join } from "node:path";
import type { Sensor } from "./protocol.ts";
import { sensorName } from "./sensor-names.ts";

export type Labels = Record<string, string>;

export const defaultLabelsPath = (): string => join(process.env.APPDATA ?? "", "HWAX", "labels.json");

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

export class LabelStore {
  labels: Labels = {};
  private path: string;
  private mtime = -1;

  constructor(path: string = defaultLabelsPath()) {
    this.path = path;
  }

  async refresh(): Promise<Labels> {
    try {
      const m = (await stat(this.path)).mtimeMs;
      if (m !== this.mtime) {
        this.labels = parseLabels(await readFile(this.path, "utf8"));
        this.mtime = m;
      }
    } catch {
      this.labels = {};
      this.mtime = -1;
    }
    return this.labels;
  }
}
