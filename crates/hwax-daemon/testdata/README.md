# Test data

## `superio/`: Super I/O register dumps from real boards

Each file is one chip of one board, taken from a LibreHardwareMonitor (or Open Hardware Monitor) report that its
author published in a public issue. The report holds both the sensor tree and the raw register tables of the chip,
so the decoding in `src/providers/superio.rs` can be checked against what LHM showed on the same machine.

File name: `<board-slug>-<chip>.txt`.

```
# source: <url of the issue, comment or attachment>
# lhm: <version>, notes
# note: <optional, repeatable>
slot: 0                 0 = port 0x2E, 1 = 0x4E
chip: 0xD428            chip id as read from the Super I/O
base: 0x0290            hardware monitor base address
board_vendor: ...       SMBIOS baseboard manufacturer
board: ...              SMBIOS baseboard product
cpu: intel              only on Intel boards: MSI wires the NCT6687D differently there
[regs]
0x0000: 00 11 22 -- ... 16 bytes per line; `--` and absent lines = not in the dump
[expect]
Temperature CPU = 41.0  <Temperature|Voltage|Fan> <LHM sensor name> = <current value>
```

Register address: `bank << 8 | index` (Nuvoton NCT67xx), plain index (ITE, bank 0), `page << 8 | index` (NCT6687D).

Things to know before comparing:

- `[expect]` is what **that LHM version** showed, under its names. It is not a corrected or ideal value: old versions
  lack dividers for many boards (names like `Voltage #3` are raw pin voltages) and some versions label inputs wrongly.
- LHM samples the sensors shortly before it dumps the registers. Fast-moving values (Vcore, CPU temperature, fan
  speed) and floating `AUXTIN` inputs can differ for that reason.
- The port is not written in the reports. `slot` follows the usual wiring: 0x2E for the main chip, 0x4E for NCT6687D
  and for a secondary ITE chip.
- An expectation HWAX must not reproduce is commented out, with the reason in front of it.
- A file with an empty `[expect]` is a register dump only (the report's LHM/OHM version listed no sensors).

## Licence

The files contain only factual data: hardware register values, the board's SMBIOS identity and the sensor readings,
quoted from publicly posted reports, each with a link to its source. No other part of the reports is reproduced
(no serial numbers, UUIDs, user, host or disk names). The reports belong to their authors.
