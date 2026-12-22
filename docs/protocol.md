# Rapture FOXTROT — configuration protocol

Status tags: **[verified: test]** = observed on the real keyboard (logged
with `tools/hid-cli`), **[verified: RE]** = read off the vendor binary
`DeviceDriver.exe` from the vendor software (not part of this repository; addresses below are virtual
addresses, image base `0x400000`), **[ref: ak820]** = matches the MIT project
wsclx/ak820pro-modder (`crates/ak820-protocol/src/legacy*.rs`, `docs/*.md`) for
the AJAZZ AK820 `0C45:800A`, which uses the same vendor framework,
**[estimate]** = inferred, not yet confirmed.

The disassembly is produced by `tools/re/disasm.py`; constant packet templates
at call sites by `tools/re/packets.py`.

## 1. Transport

| Item | Value | Source |
|---|---|---|
| Device | VID `0C45`, PID `8005` (alt `8006`; 2.4G dongle `FEFE` MI_03 in `config.xml`, not ours) | [verified: test] hid-enum, `config.xml` |
| Interface | MI_02, usage page `0xFF13`, usage `0x01` | [verified: test] |
| Reports | 64-byte feature / input / output, **no report ID** | [verified: test] descriptor |
| Host buffer | 65 bytes: `00` + 64 payload | [verified: test] |
| Write | `HidD_SetFeature(h, buf, 0x41)` (fn `0x4512e0`) | [verified: RE] |
| Read | `DeviceIoControl` IOCTL `0xB0192` = get feature (fn `0x451380`) | [verified: RE] |

### Send routines

* **Normal** `0x44ed70` (`thiscall(buf, len, wantReply)`): `Sleep(35)` (XML
  `cmd_delaytime`), SetFeature, if reply wanted `Sleep`, GetFeature and require
  `reply[3] == 0x01`. Buffers longer than 0x41 are sent as raw 64-byte chunks
  with `Sleep(35)` between chunks, up to 10 retries. [verified: RE]
* **Fast** `0x44ef60` (live lighting / music): `Sleep 5`, Set, `Sleep 5`, Get;
  if `reply[3] == 0xFF` (busy) resend once; require `reply[3] == 0x01`; data
  chunks with `Sleep 2`, whole frame ≤ 100 ms. [verified: RE]
* **Read** `0x44f240`: `Sleep 3`, Set command, `Sleep 5`, Get ack
  (`[3] == 1`), then N × (`Sleep 3`, GetFeature 64 B), budget 360 ms. [verified: RE]
* `0x44f490`, `0x4510c0`, `0x4511a0` use WriteFile/ReadFile with 33-byte
  output reports — the 2.4G dongle path, not applicable to the wired board.
  [verified: RE]

### Acknowledge / busy / read pointer

* Command reply echoes the command: `04 <cmd> 00 01 …` = OK. [verified: test]
  (`04 f5 00 01 … 09` reply to colour-bank read)
* `reply[3] == 0xFF` = busy. [verified: RE] (fast path) / [ref: ak820]
* Without SAVE, FINISH answers `FF` and the device stays busy ~2 s; START is
  retried while busy. [ref: ak820] `docs/PROTOCOL.md`
* Status `00` with the command echoed = **not processed yet**. With a precise
  5 ms sleep between SET and GET (Rust `thread::sleep`), `04 13` answers `00`
  every time; with 50 ms or 200 ms it answers `01`, and re-reading the reply
  once more is enough (debug log `polls=1`). The vendor's `Sleep(5)` lasts
  ~15 ms under the default Windows timer resolution, which is why the vendor
  gets away with a single GET. → the library re-GETs while the echo carries
  `00` (`Timing::pending_polls`). [verified: test, 2026-12-01]
* `04 F5` answers `FF` after every completed write (the final FINISH is sent
  without reading its reply). Sending FINISH and re-sending `04 F5` gives `01`.
  [verified: test]
* After a read no FINISH is needed: a write straight after a read succeeds
  (probe `p1-read-nofinish-write`); FINISH after a read
  is answered `FF` and is harmless (`probe-p2-two-reads-write.txt`).
  [verified: test]
* START (`04 18`) may answer `FF`; the following `04 13` still succeeds.
  Re-sending START is wrong (the keyboard then treats the next packet
  differently). The vendor does not check the START reply. [verified: test + RE]
* Echo `00` that persists after polling on `04 F5` = an earlier read is still
  being served; draining 9 GETs and re-sending `04 F5` recovers. [verified: test]
* Lighting changes persist to flash even without SAVE → writes wear flash,
  don't stream through the onboard commands. [ref: ak820]

## 2. Control packets

All control packets are 64 bytes, `04 <cmd> <sub> 00 00 00 00 00 <b8> <b9> …`
(rest zero).

| Cmd | Name | b8 | Source |
|---|---|---|---|
| `04 18` | START transaction | flag 0 | [verified: RE] |
| `04 02` | SAVE / commit | – | [verified: RE] |
| `04 F0` | FINISH | flag 0 | [verified: RE] |
| `04 13` | lighting preamble | 1 = one data packet follows | [verified: RE] `0x42afd0`, `0x44b7e8` |
| `04 23` | colour bank write | 9 = chunks | [verified: RE] `0x44b945` |
| `04 F5` | colour bank read | 9 (RGB) / 3 (mono) | [verified: test] |
| `04 20` | direct (live) frame | 8 (RGB) / 3 (mono) | [verified: RE] `0x427f60`, `0x432930` |
| `04 11` | keymap base layer | 9 | [verified: RE] `0x418550` |
| `04 27` | keymap Fn layer | 9 | [verified: RE] `0x418550` |
| `04 19` | macro START | – | [verified: RE] `0x42d5e0` |
| `04 15` | macro data | chunks | [verified: RE] `0x42d5e0` |
| `04 17 01` | system settings | 1 | [verified: RE] `0x4141a0` |
| `04 28` | clock (screen models) | – | [verified: RE]; unused, XML `screen = 0` |
| `04 72` | TFT upload | – | [verified: RE]; unused |

No dedicated "factory reset" device command exists in the binary: of the 41
call sites of `0x44ed70`, none sends an unclassified command, and the Factory
Reset handler (`0x4148cd` → `0x43f580`, `0x43fa60`, `0x414b30`) only resets UI,
registry autostart (`…\CurrentVersion\Run`, `DeviceDriver.exe -hide`) and the
SQLite profile DB. A device reset is therefore composed of default lighting,
default keymap (all slots `00`), empty macros and default settings. [estimate]
from [verified: RE]

## 3. Lighting (global effect)

Sequence (fn `0x42afd0`) [verified: RE]:

1. START (flag 0)
2. `04 13`, b8 = 1
3. data packet (64 B):

| Byte | Meaning | Source |
|---|---|---|
| 0 | mode | [verified: RE] |
| 1, 2, 3 | R, G, B | [verified: RE] (packed R = low byte) |
| 8 | struct +0x1c — "colourful" flag, 1 = on (UI checkbox checked iff == 1, `0x42ac22`). Static + colourful = per-key rainbow (readback: 10 hues). Breath + colourful stayed red over 5 s of sampling | [verified: RE + test] |
| 9 | struct +0x10 — brightness 0–5; 0 and 1 render dark, 2–5 = 25/50/75/100 % | [verified: RE] offset, [verified: test] levels |
| 10 | struct +0x14 — speed 0–5, higher = faster (Breath period ≈ 8 s at 1, ≈ 2.4 s at 5) | [verified: RE] offset, [verified: test] readback sampling |
| 11 | struct +0x18 — direction, see below | [verified: RE + test] |
| 14, 15 | `AA 55` | [verified: RE] (ak820 docs say `55 AA`; our binary stores `AA 55`) |

   If mode == 0 only the mode byte is sent.
4. SAVE, 5. FINISH (flag 0, no reply wait).

Effects in UI order (strings 521–540): Static, SingleOn, SingleOff,
Glittering, Fluttering, Colourful, Breath, Spectrum, Outward, Scrolling,
Rolling, Rotating, Explode, Launch, Ripples, Flowing, Pulsating, Tilt,
Shuttle, LED Off. XML defaults: mode 11, brightness 5, speed 3 (max 5 / 5).

Default `t_light_data` rows written at `0x42b280` give mode byte, name string
and `config_func` per effect [verified: RE] (= `crates/core/src/effects.rs`):

| Mode | Effect | config_func | Mode | Effect | config_func |
|---|---|---|---|---|---|
| 01 | Static | 31 | 0B | Rolling | 37 |
| 02 | SingleOn | 33 | 0C | Rotating | 37 |
| 03 | SingleOff | 33 | 0D | Explode | 33 |
| 04 | Glittering | 33 | 0E | Launch | 33 |
| 05 | Fluttering | 33 | 0F | Ripples | 33 |
| 06 | Colourful | 03 | 10 | Flowing | 37 |
| 07 | Breath | 33 | 11 | Pulsating | 33 |
| 08 | Spectrum | 03 | 12 | Tilt | 37 |
| 09 | Outward | 33 | 13 | Shuttle | 33 |
| 0A | Scrolling | 3B | 00 | LED Off | 00 |

`config_func` bits (UI toggling `0x42aa94`..`0x42ac59`) [verified: RE]:
`01` brightness, `02` speed, `04` horizontal direction pair, `08` vertical
direction pair, `10` preset palette, `20` free colour + "colourful" checkbox.

Direction byte: radio click handler `0x42c55a` maps control `0x5b`
(`img_direction_right`) → 1, `0x5c` (left) → 0, `0x5d` (top) → 2, `0x5e`
(bottom) → 3 [verified: RE]. Effects with bit `04` show only left/right,
bit `08` only top/bottom. Observed motion (user, 2026-12-01) [verified: test]:

| Value | Rolling (horizontal) | Scrolling (vertical) |
|---|---|---|
| 0 | moves right | moves down |
| 1 | moves left | moves up |
| 2 | – | moves up |
| 3 | – | moves down |

So the vendor's horizontal arrow images are the reverse of the motion; the
library names directions by motion (`effects::Direction`).
Static `01` with `#0064FF` / `#00FF00` / `#FF0000` verified on hardware
(user confirmation + `04 F5` readback). Same numbering as AK820 [ref: ak820].

## 4. Per-key colours

### Custom mode select (`0x44b7e8`) [verified: RE] [ref: ak820]
START → `04 13` b8 = 1 → data `[80, 0…, b9 = brightness, b14..15 = AA 55]`
→ SAVE → FINISH.

### Colour bank write (`0x44b945`) [verified: RE] [ref: ak820 HW-verified]
START → `04 23` b8 = 9 → 576 raw bytes (9 × 64, no headers) → SAVE → FINISH.
Bank: entry `[light_index, R, G, B]` at offset `light_index * 4`; bytes
574–575 = `AA 55`; unused slots zero.

### Colour bank read [verified: test]
`04 F5` b8 = 9 (no START/FINISH) → Get ack `04 f5 00 01 … 09` → 9 × Get 64 B
→ 144 entries `[idx, R, G, B]`. Returns the colours **currently displayed**
in any mode, not only the custom bank; `FF` components read back as `FD`
(static `#0064FF` → `#0063FD`). [verified: test] Exact transfer function:
`readback = floor(written * 254 / 256)` per channel, checked for 233
distinct values with a 99-key gradient bank (0 mismatches); inverse in
`packet::unscale_readback` (off by one only for written 1 and 129).
Consequence: the readback cannot back up the custom bank losslessly, and the
custom bank itself is not readable while another effect is displayed. Initial state (Static
`#0064FF`, brightness 5): all 99 LEDs `#0063FD`; the set
of non-zero indices equals the 99 `light_index` values in
`layouts/rgb-keyboard.xml` exactly (the read-back is in `crates/core/tests/data/colour-bank-read.log`).

**Side effect: reading makes the LEDs flicker.** [verified: user test
2026-12-01] Back-to-back `04 F5` reads (≈4–5 reads/s, GUI live view, and
`foxtrot sample` for 20 s with no writes) make the brightness of the real
keyboard visibly flicker; with no reads it is steady. Read only on demand,
never continuously.

## 5. Direct (live) mode [verified: RE + test]

Fast transport, no START/FINISH: `04 20` b8 = 8 → 0x200 bytes (8 chunks) of
sequential `[led_index, R·b/256, G·b/256, B·b/256]` in key order → `04 02`.
Mono variant: b8 = 3, 0xC0 bytes. Used by the vendor for SW lighting and the
music visualiser (`0x432930`).

Hardware results (2026-12-01, user visual confirmation):
* All-red frames streamed for 40 s: keyboard red while streaming, back to the
  stored effect after streaming stopped → **not persisted** (RAM only).
* The stored effect returns by itself about 5–7 s after the last frame or other command
  (2026-12-22, readback; every command restarts that time), so a short blink ends with a
  frame of the colours read before it.
* LED walk (`foxtrot walk`): one white key over a dim background, all 99 keys
  lit in layout order, none missing or doubled → `light_index` mapping verified.
* Throughput with vendor delays (5 ms / 2 ms): 16.6 fps. With all fast-path
  delays at 0: 27 fps, no busy replies, frames rendered correctly. The limit is
  USB control-transfer latency (12 transfers per frame).
* Entry index byte = vendor std::map(key → light index); the walk confirms
  `light_index` is correct.

## 6. Keymap (`0x418550`) [verified: RE]

START → `04 11` (base) / `04 27` (Fn) b8 = 9 → 576-byte table → SAVE → FINISH.
Slot = 4 bytes at `slot * 4`, `AA 55` at 574. Slot index = vendor std::map of
key id; key_index assumed [estimate].

| Type | Encoding |
|---|---|
| default | `00 00 00 00` |
| mouse | `01 kind val`: L `01 01`, R `01 02`, M `01 04`, dbl? `01 03`, btn4 `01 08`, btn5 `01 10`, wheel up `03 01`, down `03 FF` |
| keyboard | `02 mods usage 00` (modifier-only `02 modbit 00 00`) |
| consumer | `03 lo hi`: play `CD`, stop `B7`, prev `B6`, next `B5`, vol+ `E9`, vol- `EA`, mute `E2` |
| system | `04 …` (enum only) |
| extra fn | `05 03` = disabled; `05 02 x` = extra function x |
| macro | `06 idx mode repeat` |
| combo | `07 a b c` |

Matches the AJAZZ enum DEFAULT/MOUSE/KEYBOARD/CONSUMER/SYSTEM/EXTRA/MACRO/CB
[ref: ak820]. Windows shortcuts are keyboard type, e.g. Win+D `02 08 07`.

## 7. Macros (`0x42d5e0`) [verified: RE]

`04 19` → `04 15` b8 = chunks → Sleep 30 → data → Sleep 30 → SAVE (no FINISH).

* Buffer 0xE00 bytes. Index: 100 slots × 4 B, slot = u16 LE offset (first
  `0x190`), `FFFFFFFF` = empty.
* Block: 8-byte header `[count lo, count hi, 0…]`, then `count` × 4-byte
  entries; next block at `off + count*4 + 8`.
* Each action = 2 entries: event `[00, 00, code, flags]` (key down `B0`, up
  `30`; mouse down `90`, up `10`, code 1 L / 2 R / 4 M) and delay
  `[lo, hi, 00, 50]`, min 10 ms.
* chunks = ceil(total / 64) + 1, `AA 55` at the last 2 bytes of chunks·64.
* Capacity: `(items + n) * 8 > 0xA8C` → error, i.e. macros + actions ≤ 337.
* The buffer is zeroed before filling; empty index slots are `FF FF FF FF`.
* Macro run mode (key action `06 idx mode repeat`) [verified: RE]: 0 once,
  1 repeat `repeat` times, 2 until the key is pressed again, 3 while held,
  4 on each click. `repeat` is used only by mode 1.
* Not HW-tested yet: whether a macro runs as recorded (timing, modifiers).

## 8. System settings (`0x4141a0`) [verified: RE]

START → `04 17 01` b8 = 1 → data → SAVE (no FINISH).

| Byte | Meaning |
|---|---|
| 0, 1 | `00 01` |
| 2, 3, 4 | disable Alt+Tab / Alt+F4 / Win [verified: RE] |
| 5 | Fn switch (meaning on the keyboard [estimate]: swaps the Fn layer of F1–F12) |
| 6 | sleep time: 0 no sleep, 1 = 3 min, 2 = 5 min, 3 = 30 min [verified: RE `0x43b644`]; vendor default for a new profile 1 (also fn_switch 0, key_respondtime 2) [verified: RE `0x401ca9`] |
| 8 | key response time 1–5 |
| 62, 63 | `AA 55` |

## 9. Not available

* Polling rate, NKRO toggle: no command in the vendor software; the HID
  descriptor exposes a 120-bit NKRO keyboard on MI_01 permanently. [verified: RE/test]
* Reading lighting mode, keymap, macros or settings back: no read command.
* Firmware update: external `FirmwareUpdateTool.exe` from an upgrade URL that
  is empty in `config.xml`; no image available → no flashing (ADR-0002).

## User manual facts (RPT-GK98xxxx manual, 2025-07-16) [verified: vendor manual]

* Built-in Fn combinations (Windows mode), listed in `app/src/lib/fnbuiltin.ts`:
  Fn+F1…F12 This PC / mail / Windows Search / web search / calculator /
  music player / previous / play-pause / next / mute / volume − / volume +;
  Fn+Win Windows-key lock; Fn+P Print Screen; Fn+End backlight colour
  (rainbow, red, orange, yellow, green, cyan, blue, purple, white); Fn+Home
  next effect (19 effects); Fn+~ backlight on/off; Fn+↑/↓ brightness
  (5 levels 0–100 %); Fn+←/→ speed (5 steps, default 4); Fn+W / Fn+M held
  3 s Windows / Mac mode.
* **Fn+Esc held 3 s = factory reset** (backlight flashes white 3×). This is
  the recovery path for onboard settings; core refuses to remap Fn+Esc.
* Settings are kept in the keyboard over power loss. The keyboard sleeps
  with the computer (matches ADR-0010). Status LEDs top to bottom: NumLock,
  CapsLock, Windows-key lock (wired model).
* The Fn+End/Home/~/arrow combos change the onboard lighting behind the
  app's back; the app does not see that (no read command).
