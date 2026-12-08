//! Low-level debugging tool for the vendor feature-report interface.
//!
//! Opens the first HID collection matching VID/PID/usage page (default
//! 0C45:8005, usage page 0xFF13) and exchanges raw 64-byte feature reports.
//!
//! Commands:
//!   get                      read one feature report
//!   send <hex...>            send one feature report (payload, zero padded to 64)
//!   xfer <hex...> [-r N]     send, wait, read N reports (default 1)
//!   script <file>            run lines of `send`/`get`/`xfer`/`sleep <ms>`
//!
//! Every exchange is printed and appended to `hid-cli.log` in the current directory.

use std::fs::OpenOptions;
use std::io::Write;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use hidapi::{HidApi, HidDevice};

const VID: u16 = 0x0C45;
const PID: u16 = 0x8005;
const USAGE_PAGE: u16 = 0xFF13;
const PRE_DELAY: Duration = Duration::from_millis(35);
const POST_DELAY: Duration = Duration::from_millis(5);

struct Session {
    dev: HidDevice,
    log: std::fs::File,
}

impl Session {
    fn note(&mut self, line: &str) {
        println!("{line}");
        let _ = writeln!(self.log, "{line}");
    }

    fn send(&mut self, payload: &[u8]) -> Result<()> {
        if payload.len() > 64 {
            bail!("payload longer than 64 bytes");
        }
        let mut wire = [0u8; 65];
        wire[1..=payload.len()].copy_from_slice(payload);
        std::thread::sleep(PRE_DELAY);
        self.dev
            .send_feature_report(&wire)
            .context("send_feature_report")?;
        self.note(&format!("> {}", hex(&wire[1..])));
        Ok(())
    }

    fn get(&mut self) -> Result<[u8; 64]> {
        let mut buf = [0u8; 65];
        let n = self
            .dev
            .get_feature_report(&mut buf)
            .context("get_feature_report")?;
        let mut out = [0u8; 64];
        out.copy_from_slice(&buf[1..]);
        self.note(&format!("< {} (n={n})", hex(&out)));
        Ok(out)
    }
}

fn hex(b: &[u8]) -> String {
    // Trim trailing zeros for readability but keep at least 16 bytes.
    let end = b
        .iter()
        .rposition(|&x| x != 0)
        .map_or(0, |p| p + 1)
        .max(16)
        .min(b.len());
    let mut s: Vec<String> = b[..end].iter().map(|x| format!("{x:02x}")).collect();
    if end < b.len() {
        s.push(format!("...(+{} zero)", b.len() - end));
    }
    s.join(" ")
}

fn parse_bytes(args: &[String]) -> Result<Vec<u8>> {
    let joined: String = args.join("").replace([' ', ','], "");
    if !joined.len().is_multiple_of(2) {
        bail!("odd number of hex digits");
    }
    (0..joined.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&joined[i..i + 2], 16).with_context(|| format!("bad hex at {i}"))
        })
        .collect()
}

fn open() -> Result<HidDevice> {
    let api = HidApi::new()?;
    let info = api
        .device_list()
        .find(|d| d.vendor_id() == VID && d.product_id() == PID && d.usage_page() == USAGE_PAGE)
        .context("vendor interface 0C45:8005 / 0xFF13 not found")?;
    Ok(info.open_device(&api)?)
}

fn run(sess: &mut Session, cmd: &str, rest: &[String]) -> Result<()> {
    match cmd {
        "get" => {
            sess.get()?;
        }
        "send" => sess.send(&parse_bytes(rest)?)?,
        "xfer" => {
            let (reads, bytes) = match rest.iter().position(|a| a == "-r") {
                Some(p) => (
                    rest.get(p + 1)
                        .context("-r needs a number")?
                        .parse::<usize>()?,
                    [&rest[..p], &rest[p + 2..]].concat(),
                ),
                None => (1, rest.to_vec()),
            };
            sess.send(&parse_bytes(&bytes)?)?;
            std::thread::sleep(POST_DELAY);
            for _ in 0..reads {
                sess.get()?;
                std::thread::sleep(Duration::from_millis(3));
            }
        }
        "sleep" => std::thread::sleep(Duration::from_millis(rest.first().context("ms")?.parse()?)),
        other => bail!("unknown command {other}"),
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else {
        bail!("usage: hid-cli get | send <hex> | xfer <hex> [-r N] | script <file>");
    };
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open("hid-cli.log")?;
    let mut sess = Session { dev: open()?, log };
    sess.note(&format!("# hid-cli {}", args.join(" ")));
    if cmd == "script" {
        let text = std::fs::read_to_string(args.get(1).context("script file")?)?;
        for line in text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let parts: Vec<String> = line.split_whitespace().map(String::from).collect();
            run(&mut sess, &parts[0], &parts[1..])?;
        }
        Ok(())
    } else {
        run(&mut sess, cmd, &args[1..])
    }
}
