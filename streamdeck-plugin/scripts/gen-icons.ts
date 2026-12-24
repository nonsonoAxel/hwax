// Regenerates every icon from ../assets/hwax-mark.svg: node scripts/gen-icons.ts
import { Resvg } from "@resvg/resvg-js";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";

const root = new URL("../../", import.meta.url);
const at = (p: string): URL => new URL(p, root);
const src = readFileSync(at("assets/hwax-mark.svg"), "utf8");
const [vx, vy, vw, vh] = src.match(/viewBox="([^"]+)"/)![1]!.split(" ").map(Number) as [number, number, number, number];
const inner = src.replace(/^[\s\S]*?<svg[^>]*>/, "").replace(/<\/svg>\s*$/, "");
// Small sizes (<= 64 px): thicker strokes and dots so the mark survives downscaling.
const bold = inner.replace(/stroke-width="32"/, 'stroke-width="60"').replace(/r="4[01]"/g, 'r="62"').replace(/r="39"/g, 'r="62"');
const mono = bold.replace(/<defs>[\s\S]*<\/defs>/, "").replace(/(fill|stroke)="(?!none)[^"]*"/g, '$1="#FFFFFF"');

const place = (body: string, box: number, scale: number): string => {
  const s = (box * scale) / Math.max(vw, vh);
  return `<g transform="translate(${(box - vw * s) / 2} ${(box - vh * s) / 2}) scale(${s}) translate(${-vx} ${-vy})">${body}</g>`;
};
const tile = (box: number, small = false): string =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${box} ${box}" width="${box}" height="${box}"><rect width="${box}" height="${box}" rx="${box * 0.22}" fill="#10131C"/>${place(small ? bold : inner, box, small ? 0.84 : 0.74)}</svg>`;
const glyph = (box: number): string =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${box} ${box}" width="${box}" height="${box}">${place(mono, box, 0.94)}</svg>\n`;
/** Sensor Group: rows of a name and its value, on the 20 px grid. */
const rows = (box: number, scale: number, colors: string[]): string =>
  `<g transform="translate(${(box * (1 - scale)) / 2} ${(box * (1 - scale)) / 2}) scale(${(box * scale) / 20})" fill="none" stroke-width="2.4" stroke-linecap="round">${[4, 10, 16]
    .map((y, i) => `<path stroke="#FFFFFF" d="M2.5 ${y}h6"/><path stroke="${colors[i % colors.length]}" d="M14 ${y}h3.5"/>`)
    .join("")}</g>`;
const png = (svg: string, n: number): Buffer => Buffer.from(new Resvg(svg, { fitTo: { mode: "width", value: n } }).render().asPng());

const ico = (sizes: number[]): Buffer => {
  const imgs = sizes.map((n) => png(tile(256, n <= 64), n));
  const head = Buffer.alloc(6 + 16 * sizes.length);
  head.writeUInt16LE(1, 2);
  head.writeUInt16LE(sizes.length, 4);
  let off = head.length;
  sizes.forEach((n, i) => {
    const e = 6 + 16 * i;
    head[e] = n & 255;
    head[e + 1] = n & 255;
    head.writeUInt16LE(1, e + 4);
    head.writeUInt16LE(32, e + 6);
    head.writeUInt32LE(imgs[i]!.length, e + 8);
    head.writeUInt32LE(off, e + 12);
    off += imgs[i]!.length;
  });
  return Buffer.concat([head, ...imgs]);
};

const sd = "streamdeck-plugin/com.hwax.monitor.sdPlugin/imgs/";
writeFileSync(at("assets/hwax.ico"), ico([16, 20, 24, 32, 40, 48, 64, 256]));
writeFileSync(at("assets/hwax-256.png"), png(tile(256), 256));
writeFileSync(at(sd + "plugin/marketplace.png"), png(tile(256), 256));
writeFileSync(at(sd + "plugin/marketplace@2x.png"), png(tile(512), 512));
writeFileSync(at(sd + "plugin/category-icon.svg"), glyph(28));
writeFileSync(at(sd + "actions/sensor/icon.svg"), glyph(20));
writeFileSync(at(sd + "actions/sensor/key.svg"), tile(144).replace('rx="31.68"', 'rx="0"') + "\n");
mkdirSync(at(sd + "actions/group"), { recursive: true });
writeFileSync(at(sd + "actions/group/icon.svg"), `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" width="20" height="20">${rows(20, 1, ["#FFFFFF"])}</svg>\n`);
writeFileSync(at(sd + "actions/group/key.svg"), `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 144 144" width="144" height="144"><rect width="144" height="144" fill="#10131C"/>${rows(144, 0.62, ["#4FA3FF", "#7BD88F", "#C792EA"])}</svg>\n`);
