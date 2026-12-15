# rethink (Rust rewrite)

**This repository is a full Rust rewrite of [anszom/rethink](https://github.com/anszom/rethink).**

The original project — design, reverse engineering, protocol documentation, device maps, and the TypeScript/`rethink-cloud` implementation — is the work of [Andrzej Szombierski](https://github.com/anszom) and [the upstream contributors](https://github.com/anszom/rethink/graphs/contributors). This tree reimplements that system in Rust. Credit for the project belongs upstream.

## Use upstream instead

**If you want to run rethink, report a bug, request a device, or send a patch, go to the original repo:**

**→ [https://github.com/anszom/rethink](https://github.com/anszom/rethink)**

That is the maintained project. Installation, wiki, issues, and PRs live there.

This Rust fork is **not actively maintained**. It is a snapshot / experiment:

- Do **not** open issues or PRs here expecting review or merge.
- Device support, bugfixes, and new work should target **upstream**.
- The wiki and protocol notes you actually want are on the [upstream wiki](https://github.com/anszom/rethink/wiki).

If you already have this tree checked out, the rest of this file is only enough to build it.

---

## What rethink does

Rethink de-clouds LG ThinQ appliances: it talks to them without the official LG app/cloud and exposes them as Home Assistant MQTT. An optional **bridge** mode can still forward traffic to LG’s cloud (useful for reverse engineering, or to keep the official app working).

This fork is a **Rust-only** runtime. The former TypeScript/Node application was removed; `html/` remains as static assets for the management UI.

## Status of this fork

A working `rethink-cloud` binary exists and can enroll appliances, serve MQTT discovery to Home Assistant, and run the management UI. The tables below are what this snapshot's `register_devices!` table actually registers. They are not a support promise, and they do not copy upstream's maturity ratings.

An alias is the same handler, not a second implementation. Where one alias drops an entity, the row says so. The same `modelId` can be registered twice when ThinQ1 and ThinQ2 need different handlers.

### Air conditioners

| ThinQ modelId | Sold as | This handler |
| --- | --- | --- |
| `RAC_056905_WW`, `RAC_0B0001_WW` | DualCool wall IDU. `RAC_0B0001_WW` is an alias of the ThinQ2 handler. The same `RAC_056905_WW` id on ThinQ1 (WH09SKN-18) is `rac_056905_ww_t1`. | ThinQ2: climate, caps-filtered fan, and swing, plus Jet, energy save, energy/mFilter sensors, AI Air, and Viraat when the unit reports those caps. Display light also needs a known firmware checksum. ThinQ1: JSON status plus polled instantaneous power. |
| `WIN_056905_WW` | Window AC, for example LW1823HRSM | Climate: power, mode (Energy Saver as cool + preset `eco`), setpoint, fan, and swing. |
| `POT_056905_WW` | LP1022FVSM / LP1419IVSM portable | Climate, Jet switch, plus caps-gated energy and mFilter sensors. |
| `PAC_910604_WW` | FQ18PADNQN floor-standing | Climate, two-vane swing, wind mode, human sense, and air quality. No filter reset. |
| `DUCT_626301_WW` | Ducted IDU (PWFMDD200) | Climate with this unit's fan speeds: 2/4/6 are low/medium/high. |
| `CSL_306406_WW` | Console air conditioner | The `RAC_056905_WW` handler with console fan speeds, Jet button, filter hours, plasma, beep, display light, and auto dry. |
| `CST_570004_WW`, `CST_170004_WW` | Ceiling cassette. `CST_170004_WW` is an alias. | DualCool TLV with its own mode, fan, and swing tables. Not a RAC alias. |

### Air, water, and ventilation

| ThinQ modelId | Sold as | This handler |
| --- | --- | --- |
| `DHUM_056905_WW` | MD19GQGE0 dehumidifier | Humidifier, fan speed, current humidity, ionizer, UV nano, and bucket. |
| `DHUM_231006_WW` | Dehumidifier, protocolVer 7 | The DHUM_056905 map with this model's own mode and fan codes. |
| `HUM_056905_WW` | PuriCare humidifier | Power, mode, fan, target humidity, night, sleep, and auto. |
| `AIR_910604_WW` | AS309DWA / PuriCare 360 HIT air purifier | Power, mode (dynamic HIT `clean`/`sleep` set), fan speed range + `auto` preset, booster fan, rotation, indicator, sanitization, and sleep timer. Room temperature and humidity are not published. |
| `VENT_725601_WW`, `VENT_725601`, `Z-H0151B2SR` | Heat-recovery ventilator. The last two ids are aliases. | One fan entity for power, speed, and preset, plus CO2 and particulate readings. |
| `WHT_056905_WW` | WH27S / APHWC801M heat-pump water heater | Water-heater climate (heat pump, eco, performance, off), power draw, and hot water remaining. |
| `1WPU4CIGCR__2` | PuriCare water purifier (ATOM-U) | Read-only state and dispense totals. |
| `1WPD6CMIDR__3` | WD722RH water purifier | State plus the settings whose ThinQ-app write was captured. Ice, dispensing, and sterilisation stay read-only. |

### Refrigerators

| ThinQ modelId | Sold as | This handler |
| --- | --- | --- |
| `2REF11EIDA__4` | LF28H8330S | Fridge and freezer setpoints, and the flex drawer. |
| `2REF11EIDG__4`, `2REF11EBIW__4` | LRFXC2606S / LRFXS3106S, and LRFLC2706S for the alias | Setpoints, Ice Plus, Sabbath, Smart Learner, filter life, and water use. |
| `2REF11EICT__4` | LRYXC2606S | The EIDG controls, plus Craft Ice and the ice-maker states. Sabbath schedule is left out. |
| `2REF11EID___2` | LFXC22526S (ThinQ1) | ThinQ1 15-byte status, model-JSON setpoint tables, dynamic optional entities (Ice Plus, air/water filters, Smart Saving, Sabbath), and `ControlData` writes. |
| `2REF11EICDX_2` | LHFS28XBS | Nonlinear Celsius and linear Fahrenheit setpoints, Ice Plus, Craft Ice, Sabbath, Smart Learner, Smart Grid, water filter, and per-door events. |
| `2REF11EBIR__4` | LF21G6200S | 65-byte status, model-JSON F/C setpoints, Ice Plus, Sabbath, Smart Learner, Smart Grid, water filter (with reset), sounds, door usage, and energy. |
| `2REF11EBIAX_4` | LF30S8210S | Read-only 97-byte status: Fahrenheit setpoints, Full-Convert Drawer, door, Ice Plus, panel lock, and Cubed Ice. |
| `2REF11EBIVPC4` | Unknown | Celsius setpoints in this model's raw units, door, express freeze, and Shabbat. |
| `2REF11EII__M2`, `2REF12EII_N_2` | LMXS28626S, and GC-L228FTL1 for the alias | Setpoints from the model-JSON maps (with `2REF12EII_N_2`'s own Celsius/Fahrenheit tables). This handler does not ack the appliance. |
| `2REF12EICD__2` | Unknown | 26-byte status with nonlinear Celsius tables, 41-byte `F0 17` writes, Ice Plus, Sabbath, Smart Learner, and Craft Ice. |
| `2REF12EICDA_2` | Unknown | 26-byte status with nonlinear Celsius tables, linear Fahrenheit, Ice Plus, Sabbath, display lock, Craft Ice (`3 balls` / `6 balls`), and 41-byte `F0 17` writes. |
| `2REF12EII_P_2` | GF-L570PL / GML844PZKZ | The `2REF11EII__M2` handler with native 6..0 °C / -16..-24 °C tables, settable Pure N Fresh `Off`, Express Freeze, Smart Grid, water filter, and per-compartment `10 A8` doors. |
| `2REF12EJDD__2` | LRFDS3006D | 18-byte status with model-JSON temperature maps, Ice Plus, Smart Grid, Sabbath Mode, door, and water/fresh-air filter health. |
| `2REFT1DIC4P_U` | GF-V700BSLC | Setpoints, express freeze, and Craft Ice. |
| `2REFTBDII4P_U` | GF-L500MBL | Setpoints. A temperature write also sets the unit byte. |
| `2REFTADBN3__U` | GF-B505PL | Read-only 65-byte status: door, fridge and freezer setpoints, and Express Freeze. |
| `2RES1VE41PFA2` | T20_VS4M side-by-side | Setpoints, express freeze, Sabbath mode, water filter health, and per-door `10 A8` events. |
| `2RES1VE61NFA2` | GSJV70PZTE | Fridge and freezer setpoints, express cool, and express freeze. |
| `2RES2VE61NFA2` | GS-L6104EV | 95-byte status and 118-byte `F0 17` setpoint writes: fridge and freezer setpoints, door, summed 15-minute energy, and door usage totals. |
| `2RES1VE61PFA2` | GC-L257SLP | Setpoints, express cool, express freeze, Smart Learner, water filter status, and per-door `10 A8` events. |
| `2RES1VE61PFC2` | Side-by-Side Refrigerator (Door-in-Door, Craft Ice) | The `2RES1VE61PFA2` handler plus Craft Ice mode (`select`), display lock, and fresh air filter health. |
| `2REB1GLVB1__2` | GA-B509CMUM / GBB62PZ5CN1 | Setpoints, express cool, express freeze, and eco friendly. |
| `2REBGLUB_2P__` | GBBSJ2CCEP | Setpoints, Super Cool, Vacation, Fresh Converter, door counts, energy, and night view. |
| `2REBGLUBD1P_A` | GBBSJ11ESW | Setpoints, Super Freeze, Vacation, and Super Cool. Only the fridge door is reported. |
| `2RES1VE600FWC`, `2RES1VE61NFWA`, `2RES1VE61NFWC` | GSB470BASZ, GSX961MCCZ, and GSL761MCXV for the aliases | Setpoints and express freeze. Only `2RES1VE61NFWA` publishes Pure N Fresh filter health; only `2RES1VE61NFWC` publishes separate fridge and freezer doors (`10 A8`). |

### Washing machines

| ThinQ modelId | Sold as | This handler |
| --- | --- | --- |
| `Y_V8_Y___W.B32QEUK` | FSR7A04PG | Course and options. Run programme sends one `F0 26` frame. |
| `Y_V8_Y___W.B_2QEUK` | F2WR709S2W, F4WR7009SYW | The `Y_V8_Y___W.B32QEUK` handler (power and `run_programme` stay writable) plus native `F0 25` download presets and stored-program sensor; start, pause, Delay End, and the wash-option switches are withdrawn. |
| `F_V7_Y___W.B_2QEUK`, `F_V8_Y___W.B_2QEUK`, `F_V__Y___W.B_2QEUK`, `F_V7_Y___W.B__QEUK`, `F_V__Y___W.B__QEUK`, `F_V3_Y___W.B_2QEUK` | F4WV508S2E, F4WV709P1E (32-byte F4WV909P2TE), TW4V9RW9W / F4WV9009P2W, F2V5PS0W, WV9-1609B, F82AV35WHS. All aliases of one handler. | Course, spin, temperature, power, start, and pause (plain, long-framed `0xEB`, and enveloped `0x20` status). A 32-byte record also gets remote start and Delay End. |
| `F_VB_Y___W.B_2QEUK` | F4WV710ATR | The F_V8 record plus detergent and softener doses. Child lock is not exposed. |
| `F_C__Y___W.A__QEUK`, `F_V7_Y___W.A__QEUK` | F4WV709P1, and WV5-1275W for the alias | 30-byte status (course, options, sleep, door lock), power/start/pause, and staged `F0 26` programme start. |
| `F_V__Y___W.A__QEUK` | WV9-1409W | Course at its own offset. Start sends one `F0 26` with the settings held in HA. |
| `G2V7_Y___W.B_2QEUK` | F2NX50S9TKC | Course, temperature, spin, and power, start, and pause. |
| `N2V7_Y___W.B2_QEAP` | WX3-1208W | Strict-CRC 72-byte enveloped status, staged `Quick 14` / `Cotton` programmes, and availability-gated `F0 E5` controls. |
| `VCDWL2QEUK` | F4X7511TWS | Read-only course and status. Power is off only when the status byte is 0. |
| `VCCHL2QEUK` | WHX9016TLC washer/dryer | 71-byte enveloped status, dry level, door events, energy, and power/start/pause (`F0 A1` / `F0 E5`). |
| `F_V__F___W.B_1QEUK`, `F_V__F___W.B_2QEUK`, `F_VA_F___W.B__QEUK`, `F_V7_F___W.B__QEUK` | FV1413H2B / FV1413H2BA, V9WD128H2B, Unknown, and CV5012PC4A. The last three ids are aliases. | Course, spin, temperature, dry mode, downloaded cycle, energy, and power/start/pause, including enveloped `0x20` status. |
| `F_V7_F___W.B_2QEUK` | CV50V6S2EE washer/dryer | 32-byte status (course, temp, spin, soil, rinse, drying, locks, energy) and power, start, and pause. |
| `F_V__F___W.B__QEUK` | CV9011EC4 washer/dryer | The `F_V__F___W.B_1QEUK` handler with enveloped `0x20` status and `Cotton+` at code `0x04`. |
| `F_VB_F___W.B_2QEUK` | CV74J7S2QA washer/dryer | Course plus eco hybrid, prewash, and steam. Power, start, and pause. |
| `F_V__F___W.B__ECON` | CV9014WC2 washer/dryer | Staged course (spin, temperature, rinse, dry, delay) then start. |
| `Y_V8_F___W.B_2QEUK` | W4WR70E61 washer/dryer | Wash and dry fields, plus the wash-cycle counter. |
| `Y_V8_F___W.B32QEUK` | FWY916WBTN1 washer/dryer | The `Y_V8_Y___W.B32QEUK` handler with drying mode, Air condensing, `F0 25` programme select, `F0 26` resume, and command-ack status; omits child lock, wrinkle care, crease care, and steam softener. |
| `Y_VB_Y___W.B32QEUK` | F14R76BSTA and F4W1175YW | The Y_V8 record plus ezDispense doses (settable for `run_programme`), the drawer, and both tank-low alerts. |
| `Y_VB_F___W.B32QEUK` | F4DR711S2BA washer/dryer | The `Y_VB_Y___W.B32QEUK` handler plus drying mode, panel course defaults, detergent-empty alert, and tub / drying air temperatures. |
| `V_V__F___W.B_2QEUK` | W4X1085NWH washer/dryer | Power, pause, and run programme. It does not resume a pause. |
| `V_V__Y___W.B_2QEUK` | F4X1009NWB | The `F_V8_Y___W.B_2QEUK` handler with `auto_ack` enabled for 39-byte enveloped `0x20` status. |
| `F3L2CYU__` | WM3900HBA | Read-only power, status, and course. |
| `F3L7CYK5W_US_WIFI` | Unknown | Read-only status, course, child lock, rinse, initial time, and tub-clean count. |
| `VIC2_799_US_FACTORY` | WM3500CW (ThinQ2) | Read-only `F3L7CYK5W_US_WIFI` layout with this model's courses, downloaded cycle name, error codes, and Fresh Care. |
| `F3M2CYK__` | WM4500HBA | Read-only. Power comes from the heartbeat, not the short status record. |
| `F3P2CYUBE__`, `F3P2CYUBW__` | WM4000HWA, and WM3850HVA for the alias | Course, options, and delay, written only while Remote Start is armed. The alias publishes no TurboWash. |
| `F3P2CYVAT__` | WM3600HWA | Read-only course, time, and tub-clean count. |
| `F3P3CYK2_` | WM4200HBA | Status and course. Only power-off is writable. |
| `F24VDD` | Unknown | Course, spin, temperature, rinse, and reserve. Start and resume send the captured template. |
| `FAFXU25006` | WM5800HVA | Read-only 72-byte status. |
| `FAFXU22007` | WM6700HBA | 51-byte enveloped status, door/completion events, ezDispense telemetry, and serialized `F0 E5` / `F0 24` controls. |
| `FATIU21019` | WM8980HVA | Read-only 48-byte enveloped status sharing `F3P3CYK2_` tables plus `Spin Only`, delay, options, energy, and AI DD. |
| `T1789EFH_F`, `T1872EFHU_F`, `T1872EFFSD_F` | WT7300CW, and WT7800CV / WT7800HVA for the aliases | Course, options, power off, pause, and start from the marker-led record. Stale `0xE2` snapshots are ignored. |
| `T17A1EFHU_F` | WT7305CV / WT7305CW | Course (with panel defaults), delay (including `FF FF` resume), extra rinses, pause, power off, Start Tub Clean, Add Garment, initial time, tub-clean count, and cycle energy (enveloped and plain `20 EB`/`20 EC`). |
| `TLTU7CBP` | WT7400CV | The `T1789EFH_F` handler with 29-byte enveloped status, Cold Wash, `hours*256+min` initial time, Remote Start gating, and soak/delay/smart-course start packets. |
| `TLVE5BB` | WT21BWV6 | Read-only 50-byte status. |
| `TLXA5CFPH` | WTX5-12W top-loader | Read-only 67-byte enveloped status, course, wash time, water level, and lid lock. |
| `MI2U7B` | SideKick pedestal washer | Course, state, and drawer. Writes wait for a fresh powered-on report. |
| `WTDN3` | F2J7HG1W (ThinQ1) | Course, rinse, child lock, delay, and tub-clean count. Remaining time is 0 while off. Power, start, and pause. |
| `WTWN3`, `WTWN3H` | F4J7TN1W, and F4J7VY2WD for the alias | ThinQ1 course, wash, rinse, and options. |
| `F3L2CNV4W_WIFI` | WM3500CW (ThinQ1) | Course and remote start. There is no power-on command. |
| `F3L2CYV5W_WIFI` | WM3700HVA (ThinQ1) | Read-only status, course, soil, spin, and temperature. |

### Dryers and combos

| ThinQ modelId | Sold as | This handler |
| --- | --- | --- |
| `RV13U6AM8W_D_US_WIFI`, `RV13U7JS9W_D_US_WIFI` | DLE7300WE / DLG7301WE, and DLEX7800VE for the alias | Course (the old cycle topic is withdrawn), dry level, temperature, and error. Start is rebuilt from the last record. |
| `RV13B6BSD_D_US_WIFI` | DLEX3900B | Read-only course, dry level, temperature, and error. |
| `RV13B6ES_D_US_WIFI` | Unknown | Read-only, plus signal, more/less time, and load-item count. |
| `RV13B6AM_D_US_WIFI` | DLE3500W | Read-only `RV13B6ES_D_US_WIFI` layout with this model's courses, downloaded cycle name, Time Dry setting, and Flow Sense; omits Reduce Static, Damp Dry Signal, Turbo Steam, and load items. |
| `RV13D4ASJW_D_US` | DLEX4000W | Course, Time Dry, and AI. Writes need Remote Start. |
| `RV13D5JSD_D_US` | DLEX4200B | Read-only status except a power-off button. Completion stays latched through power-off. |
| `BDH_D30007_US`, `BDH_VI2105_US` | DLHC5502V, and DLHC4002 for the alias | Course, dry level, eco hybrid, control lock, error table, and `F0 E5` power/start/pause/resume/cycle/download controls. `BDH_VI2105_US` uses the non-digital-dial courses, ten download cycles, and a binary buzzer sensor. |
| `BDH_HI2103_EU` | RH18U8AVCW | 42-byte status with EU courses, downloaded cycles, staged settings, and `F0 E5` power/pause/resume/start/download controls. |
| `BDVG_FX0003_US` | DLEX6700B | 42-byte enveloped status, door/power/completion events, and serialized `F0 E5` course, bundle, and settings controls. |
| `UDV_TI4441_US` | DLEX8980V | Read-only 29-byte status (course, dry level, temperature, Time Dry, More/Less Time, TurboSteam, AI, options); error entities are withheld. |
| `RH10V9_CH` | Unknown heat-pump dryer | Read-only phase, live remaining minutes, and course. |
| `RH16_T_KR` | RH16VT | Course start with reserve hours, and the ten captured download courses. |
| `RC90U2_WW`, `RC90V9_WW`, `RC90V9_AUS` | RC9DN9029, RC91V9EV2Q, and DVH9-09B. The last two are aliases. The same `RC90U2_WW` id on ThinQ1 is `rc90u2_ww_t1`. | Course, dry level, eco hybrid, self cleaning, power, and pause, on both the AABB handler and the ThinQ1 adapter. |
| `RH90V9_WW` | RC10V9AV2W | The `RC90U2_WW` handler with Cotton+ and Tub Clean added; withdraws the earlier handler's extra entities. |
| `SDH_GVX5_6211` | RHX5009NHB | Course and options. Power on also wakes the dryer. |

### WashTowers

| ThinQ modelId | Sold as | This handler |
| --- | --- | --- |
| `WTL_FXU_BDV_NA_01` | WKEX200HBA, one module | Washer and dryer state, course, and time on one device. |
| `F3S1CWKB__` | WKEX200HBA washer half | Course and power. The run phase comes from the status dump, not the short record. |
| `F3S1CWK__` | WKGX201HWA washer half | Class `0x33` 45-byte status, downloaded course, cycle energy, wash-completed latch, and power on/off buttons. |
| `RV13S1AMJW_US` | WKEX200HBA dryer half | Course, dry level, and a power switch. Not an RV13B6 alias. |
| `W3S1CVK2EVS_D_US` | WKGX201HWA dryer half | Class `0x34` `RV13D5JSD_D_US` layout with power on/off buttons, control lock, remote start, downloaded course, and cycle energy; omits Damp Dry Signal. |
| `FAKPK21021` | Korean WashTower washer half | Extended `AA FF 33` (`0xEB`/`0xEC`) status, door/lock/error sensors, validated course draft selects, and `F0 24`/`F0 26`/`F0 2A`/`F0 E5` controls. |
| `BDH_D39301_KR` | Korean WashTower dryer half | Extended `AA FF 34` (`0xEB`/`0xEC`) status, error/lock sensors, validated course draft selects, and `F0 24`/`F0 26`/`F0 2A`/`F0 E5` controls. |

### Dishwashers

| ThinQ modelId | Sold as | This handler |
| --- | --- | --- |
| `H11` | DUE2BG.AKOR | Course, state, and energy. Controls are `F0 26`. |
| `N17` | LDNPQ445S | Course and settings. Power off is not cancel. |
| `N02` | LDPH7972S | The N17 settings plus Time Indicator, Dry Boost, and Night Dry. Loading a download cycle is not implemented. |
| `D0211`, `D2211` | DB365TXS / DBC435TSL, and XD3A25MB for the alias | Read-only. Course and options publish only while running. |
| `D2201` | XD3A15MB | The D0211 record plus rinse, softening, and flags. A smart course is stored, not started. |
| `D30`, `D3210` | LDT54788D, and LDP6810SS for the alias | Read-only course and options, including in Ready and Pause. |

### Kitchen

| ThinQ modelId | Sold as | This handler |
| --- | --- | --- |
| `STUDIO_HOOD` | HCED3015D, likely other hoods | Hood fan and light from the `0x43` status. |
| `WFV474PGV` | Unknown double oven | Both cavities' state, a gated remote start, timer, and cancel. Preference rows are write-only. |
| `WLSI_633_` | LSIS6338FE | Read-only oven and cooktop on the 115-byte record. |
| `WLREL6323S` | LREL6323S | Read-only oven and cooktop, plus clock and beeper writes. |
| `WLSEL6333F` | LSEL6333F | 75-byte oven/cooktop status, `40 CF` live temperature, remote Bake start/cancel, preferences, beeper volumes, and clock sync. |
| `WLRGL5825F` | LRGL5825F gas range | Read-only 62-byte oven and cooktop status with live oven temperature. |
| `WMVEM1825` | MVEM1825D/F | Oven state, hood fan and light, clock, and beeper. |
| `WMHES1738` | MHES1738F | The `WMVEM1825` handler with five vent fan speeds. |
| `WMVEL2137` | MVEL2033F | The same, with four vent speeds, sound, and clock sync. |
| `WMVEF1337F` | MVEF1337F | The `WMVEL2137` handler with 53-byte records and content-sync acks. |

### Stylers and vacuums

| ThinQ modelId | Sold as | This handler |
| --- | --- | --- |
| `ST_B_E4H01Y_APL` | S5BBP | Course, state, and the captured `ControlWifi` writes. Energy and the internal light are not published. |
| `S5MPC` | S5MPC | Its own 27-byte record: state, course, remaining time, and cycle energy. |
| `HWWA9K_F2` | CordZero A9 | State and the five captured one-byte settings. |
| `HWWA9S_F2U` | CordZero A9K (A9K-CORE3S) | Read-only 12-byte status. The content-sync envelopes are acked so the handle stays on Wi-Fi. |

### Not yet supported

As of upstream master `e1ebe57ee8e66b4444800fa752e3192f5832b930` (fetched 2026-12-15) and the open-PR search `repo:anszom/rethink is:pr is:open` (98 PRs that day) on [anszom/rethink](https://github.com/anszom/rethink), every ThinQ `modelId` named by upstream master or open pull requests is registered in the tables above.

Unlisted appliances can still be used in **bridge mode** (no HA translation). For new devices or gaps, contribute **upstream**, not here.

Research notes in this repo: [`docs/research/`](docs/research/) (start with [`THINQ2_RESEARCH.md`](docs/research/THINQ2_RESEARCH.md)). Canonical docs: [upstream wiki](https://github.com/anszom/rethink/wiki).

## Build & run (this snapshot)

Requirements: Rust **1.88+** and OpenSSL development headers (`libssl-dev` / `openssl-devel`). CA and device CSR signing happen in-process via the OpenSSL library; the `openssl` CLI is not needed at runtime.

```bash
cargo build -p rethink-cloud -p rethink-setup -p rethink-bridge -p rethink-tools
cargo test --workspace
cargo run -p rethink-cloud -- ./config.jsonc
cargo run -p rethink-setup -- 192.168.120.254 'MySSID' 'MyPassword!'
```

Docker:

```bash
docker build -t rethink .
docker run --rm -p 443:443 -p 8883:8883 -p 44401:44401 -v rethink-data:/app/data rethink
```

Network / DNS (`rethink.lgthinq.com`, etc.): follow **[upstream installation](https://github.com/anszom/rethink/wiki/Installing-rethink‐cloud)**.

### Workspace

| Crate | Role |
|-------|------|
| `rethink-util` | Codecs (TLV, CRC16, framing, MTOSP) |
| `rethink-core` | Config, HA types, device bases, ThinQ traits |
| `rethink-devices` | Per-model HA handlers + `modelId` registry |
| `rethink-bridge` | Optional LG-cloud bridge helpers |
| `rethink-cloud` | Main server |
| `rethink-setup` | SoftAP provisioning CLI |
| `rethink-tools` | packet-parser / packet-sender / capture / MCP / lgcloud-monitor / thinq-control |

Adding a device in *this* tree (for your own fork only): implement `crates/rethink-devices/src/devices/<module>.rs` with tests in the same file, then one line in the `register_devices!` table in `devices/mod.rs`. Prefer sending that work **upstream**.

Management UI defaults to port **44401**.

## Credits

- **Original project:** [anszom/rethink](https://github.com/anszom/rethink) by Andrzej Szombierski and contributors.
- **This rewrite:** a Rust reimplementation of that work. It would not exist without the upstream reverse engineering and Node/TypeScript codebase.

## Notice

LG ThinQ is used here for identification only. This project is not affiliated with LG.

## Warning

    This program is distributed in the hope that it will be useful,
    but WITHOUT ANY WARRANTY; without even the implied warranty of
    MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
    GNU General Public License for more details.

If your device breaks, you get to fix it yourself or keep both pieces.
