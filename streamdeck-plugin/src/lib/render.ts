import type { Unit } from "./protocol.ts";

export type Mode = "text" | "bar" | "graph";
export type State = "ok" | "no-sensor" | "offline" | "disabled" | "waiting";
export type RenderInput = {
  label?: string;
  value?: number;
  unit?: Unit;
  min?: number;
  max?: number;
  history?: number[];
  mode?: Mode;
  accent?: string;
  state?: State;
  warn?: number;
  crit?: number;
  strip?: boolean;
  /** Italian messages instead of English. */
  italian?: boolean;
};

const FONT = "Segoe UI, Arial, sans-serif";
const W = 144;
const BG = "#111";
const DIM = "#9AA0A6";
const CW = 0.6;

export const escapeXml = (s: string): string =>
  s
    .replace(/[\u0000-\u0008\u000B\u000C\u000E-\u001F\uFFFE\uFFFF]/g, "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&apos;");

export const fraction = (v: number, min: number, max: number): number => {
  if (!Number.isFinite(v) || !(max > min)) return 0;
  return Math.min(1, Math.max(0, (v - min) / (max - min)));
};

export const formatParts = (v: number | undefined, unit: Unit | undefined): [string, string] => {
  if (v === undefined || !Number.isFinite(v)) return ["—", ""];
  switch (unit) {
    case "Percent": return [v.toFixed(0), "%"];
    case "Celsius": return [v.toFixed(0), "°C"];
    case "Mhz": return v >= 1000 ? [(v / 1000).toFixed(2), " GHz"] : [v.toFixed(0), " MHz"];
    case "Watt": return [Math.abs(v) < 10 ? v.toFixed(1) : v.toFixed(0), " W"];
    case "Volt": return [v.toFixed(3), " V"];
    case "Rpm": return [v.toFixed(0), " RPM"];
    case "Megabyte": return v >= 1024 ? [(v / 1024).toFixed(1), " GB"] : [v.toFixed(0), " MB"];
    case "Gigabyte": return [v.toFixed(1), " GB"];
    case "Kbps": return v >= 1024 ? [(v / 1024).toFixed(1), " MB/s"] : [v.toFixed(0), " KB/s"];
    case "Mbps": return [Math.abs(v) < 100 ? v.toFixed(1) : v.toFixed(0), " MB/s"];
    case "Hour": return [v.toFixed(0), " h"];
    case "Count": return [v.toFixed(0), ""];
    default: return [String(Math.round(v * 100) / 100), ""];
  }
};

export const formatValue = (v: number | undefined, unit: Unit | undefined): string => formatParts(v, unit).join("");

export const labelSize = (s: string, px = 128, maxFs = 20, minFs = 14): number =>
  Math.max(minFs, Math.min(maxFs, px / (Math.max(1, [...s].length) * 0.55)));

export const truncate = (s: string, px: number, fs: number): string => {
  const max = Math.max(1, Math.floor(px / (fs * 0.55)));
  const a = [...s];
  return a.length <= max ? s : a.slice(0, Math.max(1, max - 1)).join("").trimEnd() + "…";
};

const safeAccent = (a: string | undefined): string => (a && /^#[0-9a-fA-F]{6}$/.test(a) ? a : "#4FA3FF");
const f1 = (n: number): string => n.toFixed(1);

const txt = (x: number, y: number, size: number, fill: string, body: string, weight = 400, anchor = "middle"): string =>
  `<text x="${x}" y="${y}" font-family="${FONT}" font-size="${f1(size)}" font-weight="${weight}" fill="${fill}" text-anchor="${anchor}">${body}</text>`;

const ems = (n: string, u: string): number => (n === "—" ? 1 : (n.length + u.length * 0.5) * CW);

const value = (v: number | undefined, unit: Unit | undefined, y: number, base: number, accent: string, cx: number, vw: number, anchor?: string): string => {
  const [n, u] = formatParts(v, unit);
  const fs = Math.min(base, vw / ems(n, u));
  const tail = u ? `<tspan font-size="${f1(fs * 0.55)}" fill="${DIM}">${escapeXml(u)}</tspan>` : "";
  return txt(cx, y, fs, accent, escapeXml(n) + tail, 700, anchor);
};

export const WARN_COLOR = "#FFB020";
export const CRIT_COLOR = "#FF4D4F";
/** Units shown scaled: [factor, first threshold still read in the raw unit]. Keep in step with `limitUnit` in ui/common.js. */
const SCALED: Partial<Record<Unit, [number, number]>> = { Mhz: [1000, 100], Megabyte: [1024, 256], Kbps: [1024, 1024] };
/** Thresholds are typed as the key shows them (12 = 12 GB); large numbers are raw ones (12288 MB), as saved up to 0.7.3. */
export const rawLimit = (t: number | undefined, unit: Unit | undefined): number | undefined => {
  const s = unit && SCALED[unit];
  return t !== undefined && s && t < s[1] ? t * s[0] : t;
};
export const alertColor = (v: number | undefined, warn?: number, crit?: number, unit?: Unit): string | undefined => {
  if (v === undefined || !Number.isFinite(v)) return undefined;
  const [w, c] = [rawLimit(warn, unit), rawLimit(crit, unit)];
  return c !== undefined && v >= c ? CRIT_COLOR : w !== undefined && v >= w ? WARN_COLOR : undefined;
};

export const sparkline = (history: number[], min: number, max: number, x0: number, y0: number, w: number, h: number, auto = false): { line: string; area: string } | null => {
  const pts = history.filter(Number.isFinite);
  if (pts.length < 2) return null;
  let lo = Math.min(min, ...pts);
  let hi = auto ? Math.max(...pts) * 1.15 : Math.max(max, ...pts);
  if (!(hi > lo)) hi = lo + 1;
  const xy = pts.map((p, i) => `${f1(x0 + (i * w) / (pts.length - 1))},${f1(y0 + h - ((p - lo) / (hi - lo)) * h)}`);
  const line = xy.join(" ");
  return { line, area: `${x0},${y0 + h} ${line} ${x0 + w},${y0 + h}` };
};

export const renderSvg = (i: RenderInput): string => {
  const state = i.state ?? "ok";
  const st = !!i.strip;
  const k = <T>(key: T, strip: T): T => (st ? strip : key);
  const w = k(W, 200);
  const h = k(W, 100);
  const cx = w / 2;
  const vw = w - 12;
  const accent = (state === "ok" && alertColor(i.value, i.warn, i.crit, i.unit)) || safeAccent(i.accent);
  const [lmax, lmin] = k([20, 14], [16, 12]);
  const ls = labelSize(i.label ?? "", w - 16, lmax, lmin);
  const label = escapeXml(truncate(i.label ?? "", w - 16, ls));
  const ly = k(28, 20);
  const [pick1, pick2, off1, off2] = i.italian ? ["Seleziona", "un sensore", "Accesso", "disattivato"] : ["Select", "a sensor", "Access", "turned off"];
  let body = "";
  if (state === "no-sensor") {
    body = txt(cx, k(66, 46), 17, DIM, pick1) + txt(cx, k(90, 70), 17, DIM, pick2);
  } else if (state === "offline") {
    body = (label ? txt(cx, ly, ls, DIM, label) : "") + `<g opacity="0.5">${txt(cx, k(84, 64), 20, "#fff", "HWAX offline")}</g>`;
  } else if (state === "disabled") {
    body = (label ? txt(cx, ly, ls, DIM, label) : "") + `<g opacity="0.6">${txt(cx, k(78, 54), 17, "#fff", off1)}${txt(cx, k(100, 76), 17, "#fff", off2)}</g>`;
  } else if (state === "waiting") {
    body = txt(cx, ly, ls, DIM, label) + txt(cx, k(94, 78), k(48, 40), DIM, "—", 700);
  } else {
    const mode = i.mode ?? "text";
    const v = i.value;
    const min = i.min ?? 0;
    const max = i.max ?? 100;
    body = txt(cx, ly, ls, DIM, label);
    if (mode === "bar") {
      body += value(v, i.unit, k(82, 60), k(40, 32), accent, cx, vw);
      const bw = w - 24;
      const by = k(104, 76);
      const fw = Math.round(fraction(v ?? NaN, min, max) * bw);
      body += `<rect x="12" y="${by}" width="${bw}" height="14" rx="3" fill="#2A2A2E"/>` + (fw > 0 ? `<rect x="12" y="${by}" width="${fw}" height="14" rx="3" fill="${accent}"/>` : "");
    } else if (mode === "graph") {
      body += value(v, i.unit, k(66, 48), k(34, 26), accent, cx, vw);
      const sy = k(80, 56);
      const sh = k(54, 40);
      body += `<line x1="8" y1="${sy + sh}" x2="${w - 8}" y2="${sy + sh}" stroke="#2A2A2E" stroke-width="1"/>`;
      const s = sparkline(i.history ?? [], min, max, 8, sy, w - 16, sh, i.unit === "Kbps" || i.unit === "Mbps");
      if (s) body += `<polygon points="${s.area}" fill="${accent}" fill-opacity="0.2"/><polyline points="${s.line}" fill="none" stroke="${accent}" stroke-width="2.5" stroke-linejoin="round" stroke-linecap="round"/>`;
    } else {
      body += value(v, i.unit, k(92, 78), k(52, 48), accent, cx, vw);
    }
  }
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}"><rect width="${w}" height="${h}" fill="${BG}"/>${body}</svg>`;
};

export const renderKey = (i: RenderInput): string => "data:image/svg+xml;charset=utf8," + encodeURIComponent(renderSvg(i));

export const renderStrip = (i: RenderInput): string => "data:image/svg+xml;base64," + Buffer.from(renderSvg({ ...i, strip: true })).toString("base64");

export type GroupRow = { label: string; value?: number; unit?: Unit; accent?: string; warn?: number; crit?: number };

/** One key with a row per sensor: label above the value for one or two rows, beside it for three or four. */
export const renderGroupSvg = (rows: GroupRow[], state: State, italian?: boolean): string => {
  if (state !== "ok" || !rows.length) return renderSvg({ state: rows.length ? state : "no-sensor", italian });
  const h = W / rows.length;
  let body = "";
  rows.forEach((r, i) => {
    const y = i * h;
    const accent = r.value === undefined ? DIM : (alertColor(r.value, r.warn, r.crit, r.unit) ?? safeAccent(r.accent));
    if (i) body += `<rect x="8" y="${f1(y - 0.5)}" width="${W - 16}" height="1" fill="#2A2A2E"/>`;
    if (rows.length < 3) {
      const [ly, vy, fs] = rows.length === 1 ? [28, 92, 52] : [23, 61, 40];
      const ls = labelSize(r.label, W - 16, 20, 16);
      body += txt(W / 2, y + ly, ls, DIM, escapeXml(truncate(r.label, W - 16, ls))) + value(r.value, r.unit, y + vy, fs, accent, W / 2, W - 12);
      return;
    }
    const [n, u] = formatParts(r.value, r.unit);
    const fs = Math.min(rows.length === 3 ? 32 : 28, 86 / ems(n, u));
    const room = W - 12 - ems(n, u) * fs - 12;
    const ls = labelSize(r.label, room, rows.length === 3 ? 22 : 20, 14);
    const mid = y + h / 2;
    body += txt(6, mid + ls * 0.36, ls, DIM, escapeXml(truncate(r.label, room, ls)), 400, "start") + value(r.value, r.unit, mid + fs * 0.36, fs, accent, W - 6, 86, "end");
  });
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${W}" viewBox="0 0 ${W} ${W}"><rect width="${W}" height="${W}" fill="${BG}"/>${body}</svg>`;
};

export const renderGroupKey = (rows: GroupRow[], state: State, italian?: boolean): string => "data:image/svg+xml;charset=utf8," + encodeURIComponent(renderGroupSvg(rows, state, italian));
