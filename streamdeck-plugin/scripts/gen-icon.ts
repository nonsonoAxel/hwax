// One-off generator for the marketplace PNG icons (manifest "Icon" must be PNG): node scripts/gen-icon.ts
import { deflateSync } from "node:zlib";
import { writeFileSync } from "node:fs";

const crcT = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
const crc = (b: Buffer): number => {
  let c = 0xffffffff;
  for (const x of b) c = crcT[(c ^ x) & 255]! ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
};
const chunk = (t: string, d: Buffer): Buffer => {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(d.length);
  const td = Buffer.concat([Buffer.from(t), d]);
  const c = Buffer.alloc(4);
  c.writeUInt32BE(crc(td));
  return Buffer.concat([len, td, c]);
};
const png = (n: number): Buffer => {
  const raw = Buffer.alloc((n * 4 + 1) * n);
  const px = (x: number, y: number): [number, number, number] => {
    const u = x / n, v = y / n;
    const cols: [number, number, number][] = [[79, 163, 255], [123, 216, 143], [199, 146, 234], [255, 184, 108]];
    const hs = [0.35, 0.6, 0.45, 0.75];
    for (let i = 0; i < 4; i++) {
      const x0 = 0.17 + i * 0.2;
      if (u >= x0 && u < x0 + 0.14 && v <= 0.82 && v >= 0.82 - hs[i]! * 0.6) return cols[i]!;
    }
    return [17, 17, 17];
  };
  for (let y = 0; y < n; y++) {
    raw[y * (n * 4 + 1)] = 0;
    for (let x = 0; x < n; x++) {
      const [r, g, b] = px(x, y);
      const o = y * (n * 4 + 1) + 1 + x * 4;
      raw[o] = r; raw[o + 1] = g; raw[o + 2] = b; raw[o + 3] = 255;
    }
  }
  const ih = Buffer.alloc(13);
  ih.writeUInt32BE(n, 0); ih.writeUInt32BE(n, 4); ih[8] = 8; ih[9] = 6;
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", ih), chunk("IDAT", deflateSync(raw, { level: 9 })), chunk("IEND", Buffer.alloc(0))]);
};
const d = "com.hwax.monitor.sdPlugin/imgs/plugin/";
writeFileSync(d + "marketplace.png", png(256));
writeFileSync(d + "marketplace@2x.png", png(512));
