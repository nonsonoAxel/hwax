export type Category = "Cpu" | "Gpu" | "Memory" | "Storage" | "Network" | "Motherboard" | "Battery";
export type Unit = "Percent" | "Celsius" | "Mhz" | "Watt" | "Volt" | "Rpm" | "Megabyte" | "Gigabyte" | "Kbps" | "Mbps" | "Hour" | "Count";
export type Sensor = {
  id: string;
  device: string;
  name: string;
  category: Category;
  unit: Unit;
  min_expected: number;
  max_expected: number;
};
export const CATEGORY_ORDER: Category[] = ["Cpu", "Gpu", "Memory", "Storage", "Network", "Motherboard", "Battery"];
export const CATEGORY_COLOR: Record<Category, string> = {
  Cpu: "#4FA3FF",
  Gpu: "#7BD88F",
  Memory: "#C792EA",
  Storage: "#FFB86C",
  Network: "#5FD7D7",
  Motherboard: "#C3CEDD",
  Battery: "#34D399",
};
export const DEFAULT_ACCENT = "#4FA3FF";
export const MIN_INTERVAL = 250;
export const MAX_INTERVAL = 10000;
export const DEFAULT_INTERVAL = 1000;
export const clampInterval = (n: unknown): number => {
  const v = Number(n);
  return Number.isFinite(v) ? Math.min(MAX_INTERVAL, Math.max(MIN_INTERVAL, Math.round(v))) : DEFAULT_INTERVAL;
};
/** A number from the saved settings, or undefined. */
export const finite = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) ? v : undefined);
export const compareSensors = (a: { category: Category; device: string; name: string }, b: { category: Category; device: string; name: string }): number =>
  CATEGORY_ORDER.indexOf(a.category) - CATEGORY_ORDER.indexOf(b.category) || a.device.localeCompare(b.device) || a.name.localeCompare(b.name);
export const stepId = (ids: string[], cur: string | undefined, delta: number): string | undefined => {
  const n = ids.length;
  if (!n) return undefined;
  const i = cur === undefined ? -1 : ids.indexOf(cur);
  return i < 0 ? ids[delta > 0 ? 0 : n - 1] : ids[(((i + delta) % n) + n) % n];
};
