# SPEC.md — Hardware Monitor Ultra-Leggero (`HWAX`)

## 1. Obiettivo & Vincoli di Progetto
Realizzare un monitor hardware per **Windows 10/11 x64** progettato esclusivamente per hardware moderno (**2016+**), pensato per essere sempre attivo in background come fornitore dati per una UI desktop minimale e un plugin Elgato Stream Deck+.

### Vincoli non negoziabili
- **Leggerezza:** Daemon target `< 15 MB` RAM e `< 0.2%` CPU a riposo/con poche sottoscrizioni.
- **Polling On-Demand:** Nessun sensore viene interrogato se non ha almeno 1 client sottoscritto.
- **Zero Legacy:** Nessun supporto a piattaforme pre-2016 (no CPU pre-Skylake/pre-Zen, no vecchi bus).
- **Anti-Cheat Safe / Fallback:** Il driver kernel (**PawnIO**) è **opzionale**. Se assente o disabilitato, il daemon avvia comunque tutti i sensori User-Mode senza errori e segnala in modo esplicito lo stato di fallback ai client.
- **Disaccoppiamento:** Servizio, UI e Plugin comunicano esclusivamente via WebSocket locale su `127.0.0.1`.

---

## 2. Struttura del Monorepo

```text
hwax/
├── SPEC.md
├── Cargo.toml                  # Cargo workspace (resolver = "2")
├── crates/
│   ├── hwax-protocol/         # Tipi condivisi, messaggi WS, enum categorie/unità
│   ├── hwax-daemon/           # Windows Service + console debug mode + hardware providers + WS server
│   └── hwax-ui/               # App desktop nativa (eframe / egui)
├── streamdeck-plugin/          # Plugin Elgato Stream Deck (TypeScript, @elgato/streamdeck SDK)
└── installer/                  # Script packaging Windows (Inno Setup .exe / WiX .msi)
```

---

## 3. Architettura dei Componenti

### 3.1 `hwax-protocol` (Libreria Rust)
Unica fonte di verità per i contratti serializzati con `serde` / `serde_json`.
- **`SensorId`:** Stringa deterministica e leggibile con formato `<categoria>.<indice_device>.<metrica>` (es. `cpu.0.load.total`, `gpu.0.temp.core`, `gpu.0.vram.used_mb`, `ram.0.load`, `storage.0.temp`, `net.0.rx_kbps`).
- **`SensorCategory`:** `Cpu`, `Gpu`, `Memory`, `Storage`, `Network`, `Motherboard`.
- **`SensorUnit`:** `Percent`, `Celsius`, `Mhz`, `Watt`, `Volt`, `Rpm`, `Megabyte`, `Gigabyte`, `Kbps`, `Mbps`.
- **`KernelStatus`:**
  - `Active { driver: "pawnio" }`
  - `FallbackUserMode { reason: String, hidden_sensors: Vec<String> }`

### 3.2 `hwax-daemon` (Servizio Windows + Modalità Console)
- **Dual-mode entrypoint:**
  - Avvio normale: si registra e gira come Windows Service (`windows-service`, account `LocalSystem`).
  - Flag `--console` (o `--dev`): gira in foreground da terminale con logging `tracing` su stdout per sviluppo e test rapidi.
- **Server WebSocket:** `tokio` + `tokio-tungstenite`, bind stretto su `127.0.0.1:17321` (porta configurabile via CLI/config).
- **Subscription Manager:**
  - Mantiene la mappa `ClientId -> { sensors: HashSet<SensorId>, interval_ms: u64 }`.
  - Calcola l'insieme attivo globale dei sensori richiesti (ref-counting).
  - Intervallo di polling clampato tra `250 ms` e `10000 ms` (default `1000 ms`).
  - I sensori lenti (es. temperatura dischi SMART/NVMe) rispettano comunque un rate-limit interno minimo (es. non più di 1 lettura ogni `5000 ms` con valore cachato tra un tick e l'altro).
- **Architettura Hardware Providers (Trait `HardwareProvider`):**
  Ogni modulo implementa:
  - `probe() -> Result<Vec<SensorDescriptor>>` (chiamato una sola volta all'avvio; se hardware non presente, il modulo viene scartato e non allocato).
  - `poll(&mut self, requested: &[SensorId]) -> HashMap<SensorId, f64>` (legge *solo* gli ID richiesti).

#### Providers previsti per fasi:
1. **Fase 1 (User-Mode puro — MVP):**
   - **GPU NVIDIA:** `nvml-wrapper` (temp core, hotspot se esposto, carico GPU, carico memory controller, VRAM usata/totale, clock core/mem, Watt, RPM/% ventole).
   - **GPU AMD / Intel:** Interfaccia pronta nel trait (`adlx` / `igcl` caricati dinamicamente via DLL se presenti, skip silenzioso se assenti).
   - **CPU Base (Win32 PDH):** Carico totale, carico per core logico, frequenza effettiva base/corrente.
   - **RAM (Win32 `GlobalMemoryStatusEx`):** Usata (GB), disponibile (GB), utilizzo (%).
   - **Storage (Win32 `IOCTL_STORAGE_QUERY_PROPERTY` + PDH):** Temperatura NVMe/SATA, attività lettura/scrittura (MB/s).
   - **Rete (Win32 IP Helper / PDH):** Download/Upload (KB/s o MB/s) per interfaccia attiva.
2. **Fase 2 (Kernel-Mode opzionale via PawnIO):**
   - Rilevamento driver `PawnIO` all'avvio.
   - Se assente → `KernelStatus::FallbackUserMode`, elencando esplicitamente `["CPU Temperatures", "CPU Package Power", "CPU Core Clocks (MSR)"]`.
   - Se presente → lettura temperatura e Watt per Intel 6ª gen+ (MSR DTS/RAPL) e AMD Ryzen Zen 1+ (SMN per Tctl/CCD + MSR RAPL per la potenza, moduli firmati `AMDFamily17` / `IntelMSR` di PawnIO.Modules incorporati nel daemon).
3. **Fase 3 (Post-v1):**
   - Super I/O post-2016 selezionati (Nuvoton `NCT679x`, ITE `IT868x`) via PawnIO per ventole case/VRM.

### 3.3 `hwax-ui` (Client Desktop `egui`)
- **Stack:** `eframe` + `egui` + `egui_extras` (`TableBuilder`) + `egui_plot`.
- **Comportamento Connessione:** Connessione automatica a `ws://127.0.0.1:17321` con retry esponenziale se il daemon si riavvia.
- **Banner di Stato Fallback:** Se `KernelStatus` è `FallbackUserMode`, mostra una barra discreta ma ben visibile in cima alla finestra: *"Modalità User-Mode attiva: PawnIO non rilevato. Sensori nascosti: Temperatura CPU, Consumo CPU."*
- **Tabella Sensori:**
  - Colonne: `Sensore` | `Attuale` | `Min` | `Max` | `Media` (+ colonna `Grafico` visibile **solo** se il toggle è attivo).
  - Raggruppamento collassabile per dispositivo/categoria.
  - **Barra di ricerca live** + **filtri a pillole** per categoria (`Tutti`, `CPU`, `GPU`, `RAM`, `Storage`, `Rete`).
  - Pulsante `Reset Min/Max/Avg`.
  - **Toggle Sparkline (OFF di default):** Quando disattivo, non alloca buffer storici e non fa rendering di grafici. Quando attivo, mantiene un ring buffer fisso di 60 campioni per i soli sensori filtrati/visibili.
- **Risparmio Risorse:** Quando la finestra è minimizzata o ridotta a icona nella tray, invia `subscribe` vuoto al daemon per azzerare il proprio consumo di polling.

### 3.4 `streamdeck-plugin` (Elgato Stream Deck+ SDK v2)
- **Stack:** TypeScript + `@elgato/streamdeck` (Node.js runtime integrato nel software Elgato).
- **Connessione Condivisa:** Un singolo WebSocket client gestisce tutti i tasti attivi del plugin, aggregando in un'unica `subscribe` solo i `SensorId` effettivamente presenti sulla pagina corrente dello Stream Deck.
- **Azione `Sensor Display` (Tasto Classico):**
  - **Property Inspector:** Interroga `sensors.list` (inoltrato dal plugin al PI) e popola una `<select>` dinamica raggruppata per `<optgroup label="Dispositivo">`.
  - Impostazioni per tasto: sensore selezionato, etichetta custom (opzionale), modalità grafica (`Solo Testo` | `Mini Barra` | `Mini Grafico`), colore accento, intervallo di aggiornamento.
  - **Rendering Tasto:** Genera un'immagine SVG 144×144 codificata in data URI passata a `action.setImage()` contenente etichetta, valore + unità e barra di riempimento (calcolata su `min_expected` / `max_expected`) oppure micro-sparkline sugli ultimi 20 valori.

---

## 4. Contratto Protocollo WebSocket (JSON)

Endpoint: `ws://127.0.0.1:17321/ws`  
Tutti i messaggi usano un campo discriminante `"op"`.

### 4.1 Server → Client: `status` (inviato subito dopo la connessione)
```json
{
  "op": "status",
  "version": "0.1.0",
  "kernel_status": {
    "mode": "fallback_user_mode",
    "reason": "PawnIO driver not installed",
    "hidden_sensors": ["CPU Temperature", "CPU Package Power"]
  }
}
```

### 4.2 Client → Server: `sensors.list`
```json
{ "op": "sensors.list" }
```

### 4.3 Server → Client: `sensors.list.result`
```json
{
  "op": "sensors.list.result",
  "sensors": [
    {
      "id": "gpu.0.temp.core",
      "device": "NVIDIA GeForce RTX 4080",
      "name": "GPU Core Temperature",
      "category": "Gpu",
      "unit": "Celsius",
      "min_expected": 20.0,
      "max_expected": 95.0
    },
    {
      "id": "gpu.0.vram.used_mb",
      "device": "NVIDIA GeForce RTX 4080",
      "name": "VRAM Used",
      "category": "Gpu",
      "unit": "Megabyte",
      "min_expected": 0.0,
      "max_expected": 16384.0
    }
  ],
  "devices": [
    {
      "id": "gpu.0",
      "port": {
        "bus": "Pcie",
        "link": { "generation": 4, "width": 16, "max_generation": 4, "max_width": 16 },
        "root": "Cpu"
      }
    }
  ]
}
```
`devices` (omesso se vuoto) indica dove è collegato il dispositivo; `id` è l'inizio degli id dei suoi sensori. `bus`: `Pcie`, `Sata`, `Usb`. `link` è la velocità PCIe negoziata all'avvio e la massima del dispositivo, `gbps` la velocità SATA, `root` è `Cpu` o `Chipset`; i campi ignoti sono omessi.

### 4.4 Client → Server: `subscribe`
Sostituisce interamente la sottoscrizione attiva del client. Inviare `"sensors": []` mette in pausa il polling per quel client.
```json
{
  "op": "subscribe",
  "interval_ms": 1000,
  "sensors": ["gpu.0.temp.core", "gpu.0.vram.used_mb", "cpu.0.load.total"]
}
```

### 4.5 Server → Client: `tick`
```json
{
  "op": "tick",
  "ts_ms": 1797337020123,
  "values": {
    "gpu.0.temp.core": 58.0,
    "gpu.0.vram.used_mb": 4210.5,
    "cpu.0.load.total": 14.2
  }
}
```

### 4.6 Server → Client: `error`
```json
{
  "op": "error",
  "code": "INVALID_REQUEST",
  "message": "Unknown operation"
}
```

### 4.7 Server → Client: `diagnostics` (solo UI)
Report testuale del probe hardware (cosa è stato trovato e perché il resto non viene letto), inviato dopo la connessione e dopo ogni nuovo probe (`sensors.refresh`, PawnIO attivato/disattivato). Lo riceve solo la UI che si connette con `?client=ui&diagnostics=1`: plugin e UI precedenti non lo ricevono. Massimo 64 righe da 200 caratteri, senza numeri di serie, nomi utente/host o percorsi.
```json
{
  "op": "diagnostics",
  "lines": ["CPU: AuthenticAMD, family 0x1A model 0x44 stepping 0x0", "Super I/O slot 1 (port 0x4E): no chip answered"]
}
```

---

## 5. Roadmap Operativa per Milestone

- **Milestone 1 — Workspace + Daemon User-Mode MVP:**
  - Setup Cargo workspace (`hwax-protocol`, `hwax-daemon`).
  - Implementazione `hwax-protocol` con unit test di serializzazione JSON.
  - Implementazione `hwax-daemon` in modalità `--console` con server WebSocket, Subscription Manager (polling on-demand), e primi provider User-Mode: CPU Load (PDH), RAM, GPU NVIDIA (`nvml-wrapper`), Storage (temp/attività) e Rete.
- **Milestone 2 — UI Desktop (`hwax-ui`):**
  - App `egui` collegata al WebSocket con auto-reconnect.
  - Banner stato Fallback PawnIO.
  - Tabella con ricerca, filtri categoria, Min/Max/Avg, reset, toggle sparkline (OFF di default) e pausa polling su finestra minimizzata.
- **Milestone 3 — Stream Deck+ Plugin:**
  - Progetto TypeScript `@elgato/streamdeck`.
  - WebSocket singleton condiviso + Property Inspector con tendina dinamica da `sensors.list`.
  - Renderer SVG 144×144 (solo testo, mini-barra, mini-grafico).
- **Milestone 4 — Servizio Windows, PawnIO & Installer:**
  - Wrapper `windows-service` reale nel daemon.
  - Integrazione provider PawnIO (Intel MSR + AMD SMU) con fallback automatico.
  - Script Inno Setup (`.exe`) o WiX (`.msi`) per installare servizio, UI e opzionalmente PawnIO.
