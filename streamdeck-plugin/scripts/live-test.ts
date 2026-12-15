import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { HwaxClient } from "../src/lib/client.ts";
import { CATEGORY_COLOR, type Sensor } from "../src/lib/protocol.ts";
import { renderSvg, type Mode } from "../src/lib/render.ts";

const out = resolve(process.argv[2] ?? "live-out");
mkdirSync(out, { recursive: true });
const c = new HwaxClient(process.env.HWAX_URL);
const until = <T>(f: () => T | undefined, ms: number): Promise<T> =>
  new Promise((res, rej) => {
    const t0 = Date.now();
    const i = setInterval(() => {
      const v = f();
      if (v !== undefined) (clearInterval(i), res(v));
      else if (Date.now() - t0 > ms) (clearInterval(i), rej(new Error("timeout")));
    }, 50);
  });

const ticks: Record<string, number>[] = [];
c.onTick = (v) => ticks.push(v);
c.start();
try {
  const list: Sensor[] = await until(() => c.sensors ?? undefined, 8000);
  const pick = (u: string[]) => list.find((s) => u.includes(s.unit));
  const chosen = [pick(["Percent"]), pick(["Celsius"]), pick(["Kbps", "Mbps"])].filter((s): s is Sensor => !!s);
  c.subscribe(chosen.map((s) => s.id), 250);
  await until(() => (ticks.length >= 5 ? true : undefined), 10000);
  const files: string[] = [];
  const hist = (id: string) => ticks.map((t) => t[id]).filter((v): v is number => typeof v === "number").slice(-20);
  for (const s of chosen)
    for (const mode of ["text", "bar", "graph"] as Mode[]) {
      const h = hist(s.id);
      const f = join(out, `${s.id.replace(/[^\w.-]/g, "_")}.${mode}.svg`);
      writeFileSync(f, renderSvg({ label: s.name, value: h.at(-1), unit: s.unit, min: s.min_expected, max: s.max_expected, history: h, mode, accent: CATEGORY_COLOR[s.category], state: "ok" }));
      files.push(f);
    }
  for (const st of ["offline", "no-sensor", "waiting"] as const) {
    const f = join(out, `state.${st}.svg`);
    writeFileSync(f, renderSvg({ label: "CPU", state: st }));
    files.push(f);
  }
  c.subscribe([], 1000);
  await new Promise((r) => setTimeout(r, 300));
  console.log(`sensors total=${list.length} chosen=${chosen.map((s) => `${s.id}(${s.unit})`).join(", ")}`);
  console.log(`ticks=${ticks.length} files=${files.length} out=${out}`);
  console.log("OK");
} catch (e) {
  console.error("FAIL", e);
  process.exitCode = 1;
} finally {
  c.stop();
}
