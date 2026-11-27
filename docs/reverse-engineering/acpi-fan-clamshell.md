# ACPI/EC — Fan Control & Clamshell Flow (Reverse Engineering)

Source dumps: `C:/Projects/miPC/dsdt.dsl` + `ssdt1..28.dsl` (iasl disassembly of the
production ACPI tables). Line numbers below refer to those files. READ-ONLY analysis;
nothing here was written to the hardware.

## 1. Devices and regions involved

| Object | Location | Role |
|---|---|---|
| `\_SB.PC00.LPCB.Q_EC` | dsdt.dsl:21720 | Main EC device, `_HID PNP0C09`. All fan/lid state lives here |
| `Q_EC.ERAM` | dsdt.dsl:21754 | `OperationRegion(SystemMemory, 0xFE0B0300, 0x100)` — memory-mapped EC RAM (shared memory window, same family as the `0xFE0B0F00` used by iotsvc) |
| `Q_EC.SMA2` | dsdt.dsl (~22200) | `OperationRegion(SystemMemory, 0xFE0B0A00, 0x100)` — EC command mailbox (`CMDB`, `STAT`, `DAT0..DATC`, `DATL`) |
| `Q_EC.CMDE` | dsdt.dsl:22229 | `OperationRegion(SystemIO, 0x62, 0x0B)` — classic EC ports 0x62/0x66 (`EC62`, `EC66`, `EC6C`) |
| `\_SB.PC00.WMID` | ssdt24.dsl:73 | WMI device (`PNP0C14`, `_UID "MIFS"`) exposing method `WMAA` — the sanctioned OS-to-ACPI fan-mode entry point |
| `\_SB.PC00.LPCB.Q_EC.LID0` | dsdt.dsl:22989 | Lid device (`PNP0C0D`) |
| `\_SB.IETM` + `\_TZ.TZ00` | ssdt20.dsl / ssdt26.dsl | Intel DPTF side: temperature sensors, `_ACx` thresholds, fan power resources |
| `\_SB.PC00.LPCB.H_EC` | **not present in any dumped table** | Referenced by `External()` + `CondRefOf()` only (dsdt.dsl:176, ssdt13:30, ssdt20:58). Fan power `H_EC.UPFS`, temp `H_EC.RMPT`, lid `H_EC.RLDS/UPLD`. Either loaded from a table we did not dump or dynamically injected |

## 2. EC RAM map (ERAM @ 0xFE0B0300, offsets in bytes)

Computed from the `Field (ERAM)` declaration (dsdt.dsl:21755-22000):

| Offset | Field | Size | Meaning (from usage) |
|---|---|---|---|
| 0x00-0x04 | ECMV, ECSV, ECTV, ECKV, ECDV | 1 ea | EC MAJ/MIN/TEST/KEY/DEBUG versions |
| 0x08-0x13 | TSR0..TSRB | 12 | temperature sensors (read by `MXTP` path / IETM) |
| **0x14 bit0** | **LSTE** | 1 | **Lid state: 0 = closed, 1 = open** (source of `_LID`) |
| 0x14 bit1 | LID2 | 1 | secondary lid flag |
| 0x15 | LIDR, OKF0..4, GGTF, CPLK, ... | bits | capability/status bits |
| 0x1C | SMPT | 1 | SMBus protocol temp |
| 0x20-0x3F | SMDA | 32 | SMBus data block |
| 0x47 | OSTP | 1 | OS type stamp (written from OSYS in `_REG`) |
| **0x4A** | **SMMT** | 1 | **Silent/Manual Mode Table id** (written by WMAA set-modes 5-8; read by `_Q24`) |
| **0x4B** | **SMMD** | 1 | **SM Mode Data/duty override** (always zeroed by WMAA before setting a mode) |
| 0x4C-0x4F | TSI, HYST, TSHT, TSLT | | thermal sensor config |
| 0x56 | TSSR | 1 | sensor reset/status |
| **0x68** | **QFAN** | 1 | **Fan mode selector** (the "current mode" byte; read by `FUNR(0x16)`, written by WMAA/UCMC) |
| 0x7B | PL1F/EPOF/SAGF bits | | PL1 flag, power-off flag, silent-agg flag |
| 0x7C-0x7F | OFBI, ISSS, IOTS, WMIT | | boot flags; WMIT = WMI state token (0x11/0x22/0x33) |
| 0x80+ | ACIN, BTIN, battery block | | power/battery |
| 0xB2 | KBLL (7 bits) | | keyboard backlight level |
| 0xC0+ | VER1/2, CCI0-3, CTL0-7, MGI0-F, MGO0-F | | UBTC/UCMC mailbox |
| 0xF3 | ENEX | 1 | UBTC exchange |

## 3. Access methods inside Q_EC

- `ECRD(ref)` / `ECWT(val, ref)` (dsdt.dsl:22003, 22023): mutex-guarded (`ECMT`)
  direct read/write of the ERAM field. **`ECWT` is a plain memory write to the
  0xFE0B0300 window** — no port protocol, no command handshake.
- `RDER(off16)` / `WTER(off16, val)` (dsdt.dsl ~22040 / ~22145): byte access to
  *arbitrary* EC offsets through the SMA2 mailbox: `CMDB=0x80` (read) / `0x81`
  (write) with `DAT0=hi`, `DAT1=lo`, `DAT2=val`, `DATL=1`, then poll `CMDB==0`.
- `SRAM(addr, val)` (~22410): raw port-62/66 access, command `0x92`, then
  `EC62=addr`, `EC62=val`, returns `EC62`.
- `_GPE` (dsdt.dsl:22448): ESPI -> GPE 0x6E, else `GGPE(0x001A1080)` (overridable via SRSP).
- `_Qxx` query methods run on EC SCI events (see section 5).

## 4. Fan mode selection (table -> duty)

Entry point — WMI `WMAA` (ssdt24.dsl:371, `_SB.PC00.WMID`, first `_WDG` GUID
`{46C93E13-EE9B-4262-8488-563BCA757FEF}` region):

- **Get** (`Arg1=1`, `FUN1=0xFA00`, `FUN2=0x0800`): returns `FUNR(0x16)` = `QFAN`.
- **Set** (`FUN2=0x0800`, `FUN3 = mode`):
  - `FUN3 in {1,2,3,4,9,0x0A}` -> `ECWT(0, SMMT)`, `ECWT(0, SMMD)`,
    `ECWT(FUN3, QFAN)` — mode id goes to **QFAN (0x68)**.
  - `FUN3 in {5,6,7,8}` -> `ECWT(0, SMMD)`, `ECWT(FUN3, SMMT)` — mode id goes to
    **SMMT (0x4A)**, QFAN untouched. (SMMD is always cleared; it is a residual
    duty/data slot, never set to nonzero anywhere in the dumps.)
  - Followed by `QV20(1, 0x16)` -> WMI event notify.
- `FUNR(0x16)` (dsdt.dsl:22555+) returns `QFAN`; `FUNR(0x17)` -> `FNSP`.

`NTDP(mode)` (dsdt.dsl:22560): **OS-side table selector for DPTF** — maps the
mode id to `\_SB.ODV1` (0,1,2,4,5,6) and `Notify(IETM, 0x88)`. The actual
per-mode thermal tables (trip points `ATRP/PTRP/YTRP` -> `\_SB.AAC0/ACRT/APSV`,
consumed by `_AC0.._AC4` in ssdt26) live in the **IETM/DPTF layer (ssdt20)**,
not in the EC.

Re-application paths:
- `_Q17` and `_Q30` (EC events): `NTDP(QFAN)` — EC asks ACPI to re-apply current mode.
- `_Q24` (AC plug event): `SMMD=0`; if `CHA1 && QFAN==0x09` then `NTDP(SMMT)`
  else `SMMT=0; NTDP(QFAN)`.
- ssdt11 (UCMC/MI00 "Set performance mode"): `ECWT(n, QFAN)` + `NTDP(QFAN)` directly.
- `_Q48`/`_Q49`: clear `OD08/OD09`, `Notify(IETM,0x88)` (DPTF re-eval).

Fan on/off from DPTF: `_TZ.CVFn` -> `FNCL()` (ssdt26.dsl:363) -> `\VFNn` ->
`\_SB.PC00.LPCB.UPFS(ETMD, AC0F, AC1F)` (dsdt.dsl:21496) -> `H_EC.UPFS(...)`
(definition missing — see section 1).

## 5. Lid / clamshell flow

1. EC firmware detects lid switch -> sets **LSTE (ERAM 0x14 bit0)** -> fires SCI.
2. GPE `_GPE` (0x6E / platform) -> EC query:
   - **`_Q0C`** (dsdt.dsl:22678): lid **closed** -> `LIDS=0` (GNVS), `GFX0.CLID=0`, `Notify(LID0,0x80)`.
   - **`_Q0D`** (dsdt.dsl:22686): lid **open** -> `LIDS=1`, `GFX0.CLID=3`, `Notify(LID0,0x80)`.
3. OS reads `_LID` (dsdt.dsl:23002): `ECRD(LSTE)` -> 0/1.
4. Resume path (dsdt.dsl:21419): `LIDS = H_EC.RLDS()`; `_REG`/`_INI` sync `LIDS = LSTE` too.
5. ssdt13 (Intel Graphics `_DSM` case 0x16) can **force** lid state from software:
   `H_EC.UPLD(0|1)` + set `LIDS`/`CLID` + `Notify(LID0,0x80)` — used by mux/dock logic.

**Key negative result: no ACPI code path ties LSTE/LIDS to QFAN, SMMT, SMM-table
selection, or any EC fan write.** There is no `_LID`-conditioned fan branch, no
lid-aware `_ACx`, and no `_Qxx` for lid that touches fan fields. The
"closed-lid fan table" is **not implemented in the ACPI layer** — either the EC
firmware applies it autonomously when LSTE changes (invisible to ACPI, most
likely), or the observed behavior comes from Xiaomi PC Manager watching lid
state in user mode and calling WMAA. Nothing in the dumps shows firmware
exporting a separate clamshell table id to ACPI.

## 6. What is writable from the OS

| Target | Path | Notes |
|---|---|---|
| QFAN (0x68), SMMT (0x4A), SMMD (0x4B) | WMI `WMAA` (supported), or direct write to phys 0xFE0B0300+off via the ecram/IoTDriver kernel mapping (iotsvc already maps this family at 0xFE0B0F00) | ACPI's own `ECWT` is exactly such a memory write under mutex `ECMT`; no command handshake required |
| Thermal trip tables | NOT in EC — they are DPTF globals (`\_SB.AAC0/ACRT/APSV`, `ACTT`, ssdt20/ssdt26 `_ACx`) | Writable via IETM `_DSM`/DPTF policy, or by patching the values the same way |
| Arbitrary EC byte | `WTER`-equivalent (mailbox cmd 0x81) or port 62/66 cmd 0x92 (`SRAM`-equivalent) | Full EC space, but this is the dangerous path — only for read probes |
| Lid state | `H_EC.UPLD` (ssdt13 path) — forces a synthetic lid event | H_EC definition missing from dumps; may not be evaluable |
| LSTE | Effectively read-only from OS (EC-owned); ACPI only mirrors it into `LIDS`/`CLID` | |

## 7. Proposed READ-ONLY probes

All reads only, via the existing ecram kernel driver (`get_ecram_map()` /
`read_ecram_raw()` from iotsvc/ecram.rs) mapping physical 0xFE0B0300:

1. `ERAM[0x68]` (QFAN) — snapshot in each of the 4-5 UI fan modes -> confirms mode ids.
2. `ERAM[0x4A]`, `ERAM[0x4B]` (SMMT/SMMD) — same sweep; expect 0 in standard modes.
3. `ERAM[0x14]` bit0 (LSTE) — compare open vs closed lid (external display + closed lid).
4. `ERAM[0x08..0x13]` (TSR0..B) — sensor readout while temp changes; identify CPU/GPU/skin sensors.
5. `ERAM[0x7F]` (WMIT) — expect 0x11/0x22/0x33 after mode changes via PC Manager.
6. Clamshell experiment (the decisive one): with lid closed on external monitor,
   dump ERAM 0x40-0x70 before/after and diff. If QFAN/SMMT change **without**
   any WMI call -> firmware imposes the clamshell table autonomously. If nothing
   changes -> the clamshell behavior is either inside EC-internal RAM (not in
   this 256B window) or user-mode-driven.
7. Optional, still read-only: raw EC space probe of the "hidden" register page
   via the driver's raw-read path (if supported) — never via WTER writes.

## 8. Verdict

- **Table->duty chain**: mode id (QFAN or SMMT) is the only thermal-mode input
  ACPI exposes; the actual duty tables are split between EC firmware (duty) and
  DPTF/IETM (trip points). ACPI never writes a raw duty value (SMMD is always 0).
- **Clamshell fan policy**: imposed below ACPI — by EC firmware (most likely) or
  by Xiaomi PC Manager. Not controllable via any ACPI method we dumped.
- **Controllable from OS**: fan mode via WMI `WMAA` (sanctioned) or direct ERAM
  writes to 0x68/0x4A/0x4B via the kernel driver; that is the full extent of the
  writable surface proven by the dumps.
