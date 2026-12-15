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

const txt = (x: number, y: number, size: number, fill: string, body: string, weight = 400): string =>
  `<text x="${x}" y="${y}" font-family="${FONT}" font-size="${f1(size)}" font-weight="${weight}" fill="${fill}" text-anchor="middle">${body}</text>`;

const value = (v: number | undefined, unit: Unit | undefined, y: number, base: number, accent: string): string => {
  const [n, u] = formatParts(v, unit);
  const fs = Math.min(base, 132 / ((n.length + u.length * 0.5) * CW));
  const tail = u ? `<tspan font-size="${f1(fs * 0.55)}" fill="${DIM}">${escapeXml(u)}</tspan>` : "";
  return txt(72, y, fs, accent, escapeXml(n) + tail, 700);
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
  const accent = safeAccent(i.accent);
  const ls = labelSize(i.label ?? "");
  const label = escapeXml(truncate(i.label ?? "", 128, ls));
  let body = "";
  if (state === "no-sensor") {
    body = txt(72, 66, 17, DIM, "Seleziona") + txt(72, 90, 17, DIM, "un sensore");
  } else if (state === "offline") {
    body = (label ? txt(72, 28, ls, DIM, label) : "") + `<g opacity="0.5">${txt(72, 84, 20, "#fff", "HWAX offline")}</g>`;
  } else if (state === "disabled") {
    body = (label ? txt(72, 28, ls, DIM, label) : "") + `<g opacity="0.6">${txt(72, 78, 17, "#fff", "Accesso")}${txt(72, 100, 17, "#fff", "disattivato")}</g>`;
  } else if (state === "waiting") {
    body = txt(72, 28, ls, DIM, label) + txt(72, 94, 48, DIM, "—", 700);
  } else {
    const mode = i.mode ?? "text";
    const v = i.value;
    const min = i.min ?? 0;
    const max = i.max ?? 100;
    body = txt(72, 28, ls, DIM, label);
    if (mode === "bar") {
      body += value(v, i.unit, 82, 40, accent);
      const fw = Math.round(fraction(v ?? NaN, min, max) * 120);
      body += `<rect x="12" y="104" width="120" height="14" rx="3" fill="#2A2A2E"/>` + (fw > 0 ? `<rect x="12" y="104" width="${fw}" height="14" rx="3" fill="${accent}"/>` : "");
    } else if (mode === "graph") {
      body += value(v, i.unit, 66, 34, accent);
      body += `<line x1="8" y1="134" x2="136" y2="134" stroke="#2A2A2E" stroke-width="1"/>`;
      const s = sparkline(i.history ?? [], min, max, 8, 80, 128, 54, i.unit === "Kbps" || i.unit === "Mbps");
      if (s) body += `<polygon points="${s.area}" fill="${accent}" fill-opacity="0.2"/><polyline points="${s.line}" fill="none" stroke="${accent}" stroke-width="2.5" stroke-linejoin="round" stroke-linecap="round"/>`;
    } else {
      body += value(v, i.unit, 92, 52, accent);
    }
  }
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${W}" viewBox="0 0 ${W} ${W}"><rect width="${W}" height="${W}" fill="${BG}"/>${body}</svg>`;
};

export const renderKey = (i: RenderInput): string => "data:image/svg+xml;charset=utf8," + encodeURIComponent(renderSvg(i));
