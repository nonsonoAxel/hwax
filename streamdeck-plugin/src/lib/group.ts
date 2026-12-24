import { clampInterval, finite } from "./protocol.ts";

export const MAX_ROWS = 4;
export type Row = { sensorId?: string; label?: string; warnAbove?: number; critAbove?: number };
export type GroupSettings = { rows?: Row[]; intervalMs?: number };

/** The rows that show something, in order; tolerates anything found in the saved settings. */
export const groupRows = (s: GroupSettings): Row[] =>
  (Array.isArray(s.rows) ? s.rows.slice(0, MAX_ROWS) : [])
    .filter((r) => r && typeof r.sensorId === "string" && r.sensorId)
    .map((r) => ({
      sensorId: r.sensorId,
      label: typeof r.label === "string" ? r.label.trim().slice(0, 16) : "",
      warnAbove: finite(r.warnAbove),
      critAbove: finite(r.critAbove),
    }));

export const groupInterval = (s: GroupSettings): number => clampInterval(s.intervalMs ?? 1000);
