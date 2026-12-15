export type Category = "Cpu" | "Gpu" | "Memory" | "Storage" | "Network" | "Motherboard";
export type Unit = "Percent" | "Celsius" | "Mhz" | "Watt" | "Volt" | "Rpm" | "Megabyte" | "Gigabyte" | "Kbps" | "Mbps";
export type Sensor = {
  id: string;
  device: string;
  name: string;
  category: Category;
  unit: Unit;
  min_expected: number;
  max_expected: number;
};
export const CATEGORY_ORDER: Category[] = ["Cpu", "Gpu", "Memory", "Storage", "Network", "Motherboard"];
export const CATEGORY_COLOR: Record<Category, string> = {
  Cpu: "#4FA3FF",
  Gpu: "#7BD88F",
  Memory: "#C792EA",
  Storage: "#FFB86C",
  Network: "#5FD7D7",
  Motherboard: "#F07178",
};
export const DEFAULT_ACCENT = "#4FA3FF";
export const MIN_INTERVAL = 250;
export const MAX_INTERVAL = 10000;
export const DEFAULT_INTERVAL = 1000;
export const clampInterval = (n: unknown): number => {
  const v = Number(n);
  return Number.isFinite(v) ? Math.min(MAX_INTERVAL, Math.max(MIN_INTERVAL, Math.round(v))) : DEFAULT_INTERVAL;
};
