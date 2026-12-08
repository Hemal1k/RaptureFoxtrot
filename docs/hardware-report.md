# Hardware report — Rapture FOXTROT Wired

## Identification [verified: test, `tools/hid-enum`]

| Field | Value |
|---|---|
| VID:PID | `0C45:8005` (SONiX / Microdia MCU) |
| Manufacturer string | `HFD` |
| Product string | `Rapture FOXTROT` |
| bcdDevice | `0x0106` (= firmware 106 in vendor `rgb-keyboard.xml`) |
| Layout | 96 %, 99 keys, 18 × 6 grid, ANSI-shaped Enter, CZ/SK legends |
| Lighting | per-key RGB, 99 LEDs, no side light, no screen |

### HID interfaces

| Interface | Usage | Purpose |
|---|---|---|
| MI_00 | 0x01/0x06 | boot keyboard |
| MI_01 Col01 | consumer, report 3 | media keys |
| MI_01 Col02 | system control, report 2 | power/sleep |
| MI_01 Col03 | keyboard, report 1 | 120-bit NKRO bitmap |
| MI_01 Col04 | mouse, report 6 | mouse keys / macros |
| MI_01 Col05 | 0xFFFF, report 5 | vendor 3 bytes |
| **MI_02** | **0xFF13 / 0x01** | **configuration, 64-byte feature reports** |

## Family

The vendor tool `DeviceDriver.exe` (Beta 1.0.0.3, "Copyright 2024 Alza.cz") is
the same MFC framework as the AJAZZ AK820 Windows driver V1.0.0.5 (identical
command set, 35 ms pacing, `AA 55` trailers, the same macro/keymap encoders).
The board is therefore an ODM ("HFD") design of the SONiX-based AJAZZ/AULA
family. The AULA F99 hypothesis is **[estimate]**: plausible (99 keys, same
ODM ecosystem), not confirmed by any identifier.

No QMK/VIA support (stock SONiX firmware, no VIA usage page `0xFF60`).
OpenRGB has no `0C45:8005` entry as of this writing [estimate, to recheck].

## Capability table

| Feature | Onboard | Status |
|---|---|---|
| Global HW effects (20) + brightness/speed/direction | yes | RE done, parameter mapping needs HW test |
| Per-key static colours | yes | RE done + read verified on HW |
| Direct/live frames (SW effects) | RAM | RE done, HW test pending |
| Keymap base + Fn layer | yes | RE done, slot index needs HW test |
| Macros (100 slots) | yes | RE done |
| Win/Alt+Tab/Alt+F4 lock, sleep, key response | yes | RE done, byte order needs HW test |
| Polling rate / NKRO toggle | no | not offered by firmware/vendor |
| Read back colours | yes (`04 F5`) | verified |
| Read back mode/keymap/macros | no | none known |
| Firmware update | – | not available; no flashing |

## Strategy

* Talk to MI_02 via `hidapi` (native backends, no libusb), feature reports.
* App is the source of truth for everything the device cannot read back;
  colours are read back where possible.
* Minimise flash writes: debounce onboard writes, use direct mode for anything
  animated.
* Stock firmware stays (ADR-0002).
