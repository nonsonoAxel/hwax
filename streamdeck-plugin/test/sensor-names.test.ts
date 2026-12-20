import { test } from "node:test";
import assert from "node:assert/strict";
import { sensorLabel } from "../src/lib/labels.ts";
import { isItalian, sensorName, seriesLabel } from "../src/lib/sensor-names.ts";

// Same cases as `sensor_name_and_series_label_translations` in crates/hwax-ui/src/tr.rs.
const CASES: [string, string][] = [
  ["CPU Total Load", "Carico totale CPU"],
  ["CPU Base Clock", "Frequenza base CPU"],
  ["CPU Effective Clock", "Frequenza effettiva CPU"],
  ["CPU Temperature (Tctl/Tdie)", "Temperatura CPU (Tctl/Tdie)"],
  ["CPU Package Temperature", "Temperatura package CPU"],
  ["CPU Package Power", "Potenza package CPU"],
  ["CPU Thermal Throttling", "Throttling termico CPU"],
  ["CPU Power Throttling", "Throttling potenza CPU"],
  ["CPU Thread #12 Load", "Carico thread CPU #12"],
  ["CPU CCD2 Temperature", "Temperatura CPU CCD2"],
  ["Core #3 Effective Clock", "Core #3 — Frequenza effettiva"],
  ["Core #3 Clock", "Core #3 — Frequenza"],
  ["Core #3 Power", "Core #3 — Potenza"],
  ["Core #3 Temperature", "Core #3 — Temperatura"],
  ["GPU Core Temperature", "Temperatura core GPU"],
  ["GPU Hot Spot Temperature", "Temperatura Hot Spot GPU"],
  ["GPU Memory Junction Temperature", "Temperatura memoria GPU"],
  ["GPU Core Load", "Carico core GPU"],
  ["GPU Memory Controller Load", "Carico controller memoria GPU"],
  ["VRAM Used", "VRAM utilizzata"],
  ["VRAM Total", "VRAM totale"],
  ["GPU Core Clock", "Frequenza core GPU"],
  ["GPU Memory Clock", "Frequenza memoria GPU"],
  ["GPU Power", "Potenza GPU"],
  ["GPU Power (% TDP)", "Potenza GPU (% TDP)"],
  ["GPU Fan Speed", "Velocità ventola GPU"],
  ["GPU Thermal Throttling", "Throttling termico GPU"],
  ["GPU Power Throttling", "Throttling potenza GPU"],
  ["GPU Fan #1 Speed", "Velocità ventola GPU #1"],
  ["GPU Fan #1", "Ventola GPU #1"],
  ["Memory Load", "Utilizzo memoria"],
  ["Memory Used", "Memoria utilizzata"],
  ["Memory Available", "Memoria disponibile"],
  ["Memory Total", "Memoria totale"],
  ["Memory Commit Load", "Utilizzo memoria virtuale"],
  ["Memory Committed", "Memoria virtuale impegnata"],
  ["DIMM 2 Temperature", "Temperatura DIMM 2"],
  ["DIMM #1 Temperature", "Temperatura DIMM #1"],
  ["Drive Temperature", "Temperatura disco"],
  ["Read Rate", "Velocità lettura"],
  ["Write Rate", "Velocità scrittura"],
  ["Disk Activity", "Attività disco"],
  ["Critical Warning", "Avviso critico SMART"],
  ["Available Spare", "Blocchi di riserva"],
  ["Life Remaining", "Vita residua SSD"],
  ["Data Written", "Dati scritti"],
  ["Power-On Hours", "Ore di accensione"],
  ["Unsafe Shutdowns", "Spegnimenti improvvisi"],
  ["Media Errors", "Errori supporto"],
  ["Reallocated Sectors", "Settori riallocati"],
  ["Pending Sectors", "Settori pendenti"],
  ["Uncorrectable Sectors", "Settori non correggibili"],
  ["Download", "Download"],
  ["Upload", "Upload"],
  ["Session Downloaded", "Scaricati (sessione)"],
  ["Session Uploaded", "Caricati (sessione)"],
  ["Battery Charge", "Carica batteria"],
  ["AC Power", "Alimentazione esterna (AC)"],
  ["Battery Remaining", "Autonomia residua"],
  ["Battery Health", "Salute batteria"],
  ["Battery Power", "Potenza batteria"],
  ["Battery Voltage", "Tensione batteria"],
  ["CPU Temperature", "Temperatura CPU"],
  ["System Temperature", "Temperatura sistema"],
  ["MOS Temperature", "Temperatura MOS"],
  ["VR Temperature", "Temperatura VRM"],
  ["Chipset A Temperature", "Temperatura Chipset A"],
  ["Chipset B Temperature", "Temperatura Chipset B"],
  ["M.2 Temperature", "Temperatura M.2"],
  ["System (SYSTIN)", "Sistema (SYSTIN)"],
  ["CPU (CPUTIN)", "CPU (CPUTIN)"],
  ["Temperature #4", "Temperatura #4"],
  ["CPU Fan", "Ventola CPU"],
  ["Pump Fan", "Ventola pompa"],
  ["System Fan 3", "Ventola sistema 3"],
  ["Fan 2", "Ventola 2"],
  ["Voltage #2", "Tensione #2"],
];

test("language detection", () => {
  for (const l of ["it", "IT", "it-IT", "it_CH"]) assert.ok(isItalian(l), l);
  for (const l of [undefined, "", "en", "en-US", "de", "ita", "fr-IT"]) assert.ok(!isItalian(l), String(l));
});

test("sensor names: Italian translations, English passthrough", () => {
  for (const [raw, it] of CASES) {
    assert.equal(sensorName(raw, "it"), it, `IT ${raw}`);
    assert.equal(sensorName(raw, "en"), raw, `EN ${raw}`);
    assert.equal(sensorName(raw, undefined), raw, `default ${raw}`);
  }
  // Electrical rails, unknown names and non-numeric tokens stay unchanged.
  for (const raw of ["Vcore", "+12V", "+3.3V (3VCC)", "CPU NB/SoC", "Custom Mystery Sensor", "Fan foo", "DIMM abc Temperature", "Fan 2a", "toString", "__proto__"])
    assert.equal(sensorName(raw, "it"), raw, raw);
});

test("series labels", () => {
  for (const [raw, it] of [
    ["CPU Thread Load", "Carico thread CPU"],
    ["Core Effective Clock", "Frequenza effettiva core"],
    ["Core Clock", "Frequenza core"],
    ["Core Power", "Potenza core"],
    ["Core Temperature", "Temperatura core"],
    ["GPU Fan", "Ventola GPU"],
    ["GPU Fan Speed", "Velocità ventola GPU"],
    ["Temperature", "Temperature"],
    ["Voltage", "Tensioni"],
    ["Unknown Series", "Unknown Series"],
  ] as const) {
    assert.equal(seriesLabel(raw, "it"), it, `IT series ${raw}`);
    assert.equal(seriesLabel(raw, "en"), raw, `EN series ${raw}`);
  }
});

test("user renames take precedence over localized names", () => {
  const l = { "sensor:a": "Mia CPU" };
  assert.equal(sensorLabel(l, { id: "a", name: "CPU Total Load" }, "it"), "Mia CPU");
  assert.equal(sensorLabel(l, { id: "b", name: "CPU Total Load" }, "it"), "Carico totale CPU");
  assert.equal(sensorLabel(l, { id: "b", name: "CPU Total Load" }, "en"), "CPU Total Load");
  assert.equal(sensorLabel(l, { id: "b", name: "CPU Total Load" }), "CPU Total Load");
});
