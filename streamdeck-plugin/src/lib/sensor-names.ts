// Localized sensor names: port of `Tr::sensor_name` / `Tr::series_label` in crates/hwax-ui/src/tr.rs.
// Keep the two in sync. English (and any non-Italian language) returns the daemon's raw name.

export const isItalian = (lang: string | undefined): boolean => /^it(?:[-_]|$)/i.test(lang ?? "");

const IT: Record<string, string> = {
  // CPU
  "CPU Total Load": "Carico totale CPU",
  "CPU Base Clock": "Frequenza base CPU",
  "CPU Active Clock": "Frequenza attiva CPU",
  "CPU Temperature (Tctl/Tdie)": "Temperatura CPU (Tctl/Tdie)",
  "CPU Package Temperature": "Temperatura package CPU",
  "CPU Package Power": "Potenza package CPU",
  "CPU Thermal Throttling": "Throttling termico CPU",
  "CPU Power Throttling": "Throttling potenza CPU",
  // GPU
  "GPU Core Temperature": "Temperatura core GPU",
  "GPU Hot Spot Temperature": "Temperatura Hot Spot GPU",
  "GPU Memory Junction Temperature": "Temperatura memoria GPU",
  "GPU Core Load": "Carico core GPU",
  "GPU Memory Controller Load": "Carico controller memoria GPU",
  "VRAM Used": "VRAM utilizzata",
  "VRAM Total": "VRAM totale",
  "GPU Core Clock": "Frequenza core GPU",
  "GPU Memory Clock": "Frequenza memoria GPU",
  "GPU Power": "Potenza GPU",
  "GPU Power (% TDP)": "Potenza GPU (% TDP)",
  "GPU Fan Speed": "Velocità ventola GPU",
  "GPU Thermal Throttling": "Throttling termico GPU",
  "GPU Power Throttling": "Throttling potenza GPU",
  // RAM/DIMM
  "Memory Load": "Utilizzo memoria",
  "Memory Used": "Memoria utilizzata",
  "Memory Available": "Memoria disponibile",
  "Memory Total": "Memoria totale",
  "Memory Commit Load": "Utilizzo memoria virtuale",
  "Memory Committed": "Memoria virtuale impegnata",
  // Storage
  "Drive Temperature": "Temperatura disco",
  "Read Rate": "Velocità lettura",
  "Write Rate": "Velocità scrittura",
  "Disk Activity": "Attività disco",
  "Critical Warning": "Avviso critico SMART",
  "Available Spare": "Blocchi di riserva",
  "Life Remaining": "Vita residua SSD",
  "Data Written": "Dati scritti",
  "Power-On Hours": "Ore di accensione",
  "Unsafe Shutdowns": "Spegnimenti improvvisi",
  "Media Errors": "Errori supporto",
  "Reallocated Sectors": "Settori riallocati",
  "Pending Sectors": "Settori pendenti",
  "Uncorrectable Sectors": "Settori non correggibili",
  // Network
  "Session Downloaded": "Scaricati (sessione)",
  "Session Uploaded": "Caricati (sessione)",
  // Battery
  "Battery Charge": "Carica batteria",
  "AC Power": "Alimentazione esterna (AC)",
  "Battery Remaining": "Autonomia residua",
  "Battery Health": "Salute batteria",
  "Battery Power": "Potenza batteria",
  "Battery Voltage": "Tensione batteria",
  // Motherboard
  "CPU Temperature": "Temperatura CPU",
  "System Temperature": "Temperatura sistema",
  "MOS Temperature": "Temperatura MOS",
  "VR Temperature": "Temperatura VRM",
  "Chipset A Temperature": "Temperatura Chipset A",
  "Chipset B Temperature": "Temperatura Chipset B",
  "M.2 Temperature": "Temperatura M.2",
  "System (SYSTIN)": "Sistema (SYSTIN)",
  "CPU Fan": "Ventola CPU",
  "Pump Fan": "Ventola pompa",
  "CPU Optional Fan": "Ventola CPU opzionale",
  "Chassis Fan": "Ventola case",
  "Chipset Fan": "Ventola chipset",
  "EZ-Connect Fan": "Ventola EZ-Connect",
  "Extra Flow Fan": "Ventola Extra Flow",
  "AIO Pump": "Pompa AIO",
  "Water Pump": "Pompa liquido",
  "CMOS Battery": "Batteria CMOS",
  "Motherboard Temperature": "Temperatura scheda madre",
  "CPU Core Temperature": "Temperatura core CPU",
  "CPU Socket Temperature": "Temperatura socket CPU",
  "Chipset Temperature": "Temperatura chipset",
  "PCH Temperature": "Temperatura PCH",
  "VRM MOS Temperature": "Temperatura MOS VRM",
  "Thermistor Sensor Temperature": "Temperatura termistore",
};

// Numbered names; `(\d+)` is always the whole number token, as in tr.rs.
const IT_DYNAMIC: [RegExp, (n: string) => string][] = [
  [/^CPU Thread #(\d+) Load$/, (n) => `Carico thread CPU #${n}`],
  [/^CPU CCD(\d+) Temperature$/, (n) => `Temperatura CPU CCD${n}`],
  [/^Core #(\d+) Effective Clock$/, (n) => `Core #${n} — Frequenza effettiva`],
  [/^Core #(\d+) Clock$/, (n) => `Core #${n} — Frequenza`],
  [/^Core #(\d+) Power$/, (n) => `Core #${n} — Potenza`],
  [/^Core #(\d+) Temperature$/, (n) => `Core #${n} — Temperatura`],
  [/^GPU Fan #(\d+) Speed$/, (n) => `Velocità ventola GPU #${n}`],
  [/^GPU Fan #(\d+)$/, (n) => `Ventola GPU #${n}`],
  [/^DIMM #(\d+) Temperature$/, (n) => `Temperatura DIMM #${n}`],
  [/^DIMM (\d+) Temperature$/, (n) => `Temperatura DIMM ${n}`],
  [/^Temperature #(\d+)$/, (n) => `Temperatura #${n}`],
  [/^System Fan (#?\d+)$/, (n) => `Ventola sistema ${n}`],
  [/^Chassis Fan (#\d+)$/, (n) => `Ventola case ${n}`],
  [/^CPU Fan (#\d+)$/, (n) => `Ventola CPU ${n}`],
  [/^System (#\d+) Temperature$/, (n) => `Temperatura sistema ${n}`],
  [/^Fan (\d+)$/, (n) => `Ventola ${n}`],
  [/^Voltage #(\d+)$/, (n) => `Tensione #${n}`],
];

const IT_SERIES: Record<string, string> = {
  "CPU Thread Load": "Carico thread CPU",
  "Core Effective Clock": "Frequenza effettiva core",
  "Core Clock": "Frequenza core",
  "Core Power": "Potenza core",
  "Core Temperature": "Temperatura core",
  "GPU Fan": "Ventola GPU",
  "GPU Fan Speed": "Velocità ventola GPU",
  Voltage: "Tensioni",
};

const own = (o: Record<string, string>, k: string): string | undefined => (Object.hasOwn(o, k) ? o[k] : undefined);

/** Localized default name of a daemon sensor (unknown names and non-Italian languages pass through). */
export const sensorName = (raw: string, lang: string | undefined): string => {
  if (!isItalian(lang)) return raw;
  const s = own(IT, raw);
  if (s !== undefined) return s;
  for (const [re, f] of IT_DYNAMIC) {
    const m = re.exec(raw);
    if (m) return f(m[1] as string);
  }
  return raw;
};

/** Localized series group label from the canonical English template. */
export const seriesLabel = (raw: string, lang: string | undefined): string => (isItalian(lang) ? (own(IT_SERIES, raw) ?? raw) : raw);
