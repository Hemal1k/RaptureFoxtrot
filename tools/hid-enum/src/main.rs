//! Enumerate HID interfaces and dump their report descriptors.
//!
//! Usage: `hid-enum [VID_HEX [PID_HEX]]`
//! Prints every matching HID collection with usage page/usage, the raw report
//! descriptor (hex) and a decoded summary of report IDs and their sizes.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use hidapi::HidApi;

fn parse_hex(s: &str) -> Result<u16> {
    u16::from_str_radix(s.trim_start_matches("0x"), 16).with_context(|| format!("bad hex: {s}"))
}

#[derive(Default, Debug, Clone, Copy)]
struct Globals {
    usage_page: u32,
    report_size: u32,
    report_count: u32,
    report_id: u8,
}

/// Bits per (report kind, report id).
type Sizes = BTreeMap<(&'static str, u8), u32>;

/// Minimal HID report descriptor walker: prints items and accumulates report sizes.
fn decode(desc: &[u8]) -> (Vec<String>, Sizes) {
    let mut out = Vec::new();
    let mut sizes = Sizes::new();
    let mut g = Globals::default();
    let mut stack: Vec<Globals> = Vec::new();
    let mut i = 0usize;
    let mut depth = 0usize;
    while i < desc.len() {
        let prefix = desc[i];
        if prefix == 0xFE {
            // long item
            let len = desc.get(i + 1).copied().unwrap_or(0) as usize;
            i += 3 + len;
            continue;
        }
        let size = match prefix & 0x03 {
            3 => 4,
            n => n as usize,
        };
        let typ = (prefix >> 2) & 0x03;
        let tag = prefix >> 4;
        let mut val: u32 = 0;
        for k in 0..size {
            val |= u32::from(desc.get(i + 1 + k).copied().unwrap_or(0)) << (8 * k);
        }
        let ind = "  ".repeat(depth);
        let line = match (typ, tag) {
            (0, 0x8) | (0, 0x9) | (0, 0xB) => {
                let kind = match tag {
                    0x8 => "Input",
                    0x9 => "Output",
                    _ => "Feature",
                };
                *sizes.entry((kind, g.report_id)).or_default() += g.report_size * g.report_count;
                format!(
                    "{ind}{kind} (0x{val:x}) id={} {}x{}bit",
                    g.report_id, g.report_count, g.report_size
                )
            }
            (0, 0xA) => {
                depth += 1;
                format!("{ind}Collection (0x{val:x})")
            }
            (0, 0xC) => {
                depth = depth.saturating_sub(1);
                format!("{}End Collection", "  ".repeat(depth))
            }
            (1, 0x0) => {
                g.usage_page = val;
                format!("{ind}Usage Page (0x{val:04x})")
            }
            (1, 0x1) => format!("{ind}Logical Min ({val})"),
            (1, 0x2) => format!("{ind}Logical Max ({val})"),
            (1, 0x7) => {
                g.report_size = val;
                format!("{ind}Report Size ({val})")
            }
            (1, 0x8) => {
                g.report_id = val as u8;
                format!("{ind}Report ID (0x{val:02x})")
            }
            (1, 0x9) => {
                g.report_count = val;
                format!("{ind}Report Count ({val})")
            }
            (1, 0xA) => {
                stack.push(g);
                format!("{ind}Push")
            }
            (1, 0xB) => {
                g = stack.pop().unwrap_or_default();
                format!("{ind}Pop")
            }
            (2, 0x0) => format!("{ind}Usage (0x{val:x})"),
            (2, 0x1) => format!("{ind}Usage Min (0x{val:x})"),
            (2, 0x2) => format!("{ind}Usage Max (0x{val:x})"),
            _ => format!("{ind}item type={typ} tag=0x{tag:x} val=0x{val:x}"),
        };
        out.push(line);
        i += 1 + size;
    }
    (out, sizes)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let vid = args.first().map(|s| parse_hex(s)).transpose()?;
    let pid = args.get(1).map(|s| parse_hex(s)).transpose()?;
    let verbose = args.iter().any(|a| a == "-v");

    let api = HidApi::new().context("hidapi init")?;
    let mut devs: Vec<_> = api
        .device_list()
        .filter(|d| vid.is_none_or(|v| d.vendor_id() == v))
        .filter(|d| pid.is_none_or(|p| d.product_id() == p))
        .collect();
    devs.sort_by_key(|d| {
        (
            d.vendor_id(),
            d.product_id(),
            d.interface_number(),
            d.usage_page(),
            d.usage(),
        )
    });

    for d in devs {
        println!(
            "== {:04x}:{:04x} rel=0x{:04x} if={} usage_page=0x{:04x} usage=0x{:04x} bus={:?}",
            d.vendor_id(),
            d.product_id(),
            d.release_number(),
            d.interface_number(),
            d.usage_page(),
            d.usage(),
            d.bus_type()
        );
        println!(
            "   mfr={:?} product={:?} serial={:?}",
            d.manufacturer_string(),
            d.product_string(),
            d.serial_number()
        );
        println!("   path={}", d.path().to_string_lossy());
        match d.open_device(&api) {
            Ok(h) => {
                let mut buf = [0u8; 4096];
                match h.get_report_descriptor(&mut buf) {
                    Ok(n) => {
                        let desc = &buf[..n];
                        let hex: Vec<String> = desc.iter().map(|b| format!("{b:02x}")).collect();
                        println!("   report descriptor ({n} bytes): {}", hex.join(" "));
                        let (lines, sizes) = decode(desc);
                        for ((kind, id), bits) in sizes {
                            println!(
                                "   {kind:<7} report id=0x{id:02x}: {} bytes",
                                bits.div_ceil(8)
                            );
                        }
                        if verbose {
                            for l in lines {
                                println!("     {l}");
                            }
                        }
                    }
                    Err(e) => println!("   report descriptor: error {e}"),
                }
            }
            Err(e) => println!("   open: error {e}"),
        }
    }
    Ok(())
}
