//! `foxtrot` — command-line control for the Rapture FOXTROT keyboard.

use std::io::Write;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use foxtrot_core::device::{Layer, Timing};
use foxtrot_core::effects::{Caps, Direction, MIN_VISIBLE_BRIGHTNESS};
use foxtrot_core::io::{FeatureIo, HidIo, MockIo};
use foxtrot_core::ipc::{Client, Request, Response};
use foxtrot_core::layout::Layout;
use foxtrot_core::packet::{KeyAction, Lighting, Settings};
use foxtrot_core::{Foxtrot, Rgb};

/// `println!` that returns an error instead of panicking when stdout is
/// closed (e.g. `foxtrot sample | head`).
macro_rules! out {
    ($($arg:tt)*) => {{
        writeln!(std::io::stdout().lock(), $($arg)*)?;
    }};
}

#[derive(Parser)]
#[command(version, about = "Configure the Rapture FOXTROT keyboard")]
struct Cli {
    /// Run against the in-memory protocol model instead of a real keyboard.
    #[arg(long, global = true)]
    mock: bool,
    /// Log level filter (e.g. `debug`).
    #[arg(long, global = true, default_value = "warn")]
    log: String,
    /// Override the fast-path delay in ms (direct mode; vendor 5).
    #[arg(long, global = true)]
    fast_delay: Option<u64>,
    /// Override the delay between direct-mode chunks in ms (vendor 2).
    #[arg(long, global = true)]
    chunk_delay: Option<u64>,
    /// Override the delay before each command in ms (vendor 35).
    #[arg(long, global = true)]
    cmd_delay: Option<u64>,
    /// Override the delay between a command and reading its reply in ms (vendor 5).
    #[arg(long, global = true)]
    reply_delay: Option<u64>,
    /// Skip the initial read-back that brings the command pipe into sync.
    #[arg(long, global = true)]
    no_resync: bool,
    /// Pause in ms after the initial resync (protocol experiments).
    #[arg(long, global = true, default_value_t = 0)]
    settle: u64,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List attached keyboards.
    List,
    /// Daemon: show status.
    Status,
    /// Daemon: list profiles.
    Profiles,
    /// Daemon: activate a profile and pin it (pauses auto-switch).
    Activate { name: String },
    /// Daemon: resume automatic profile switching.
    Auto,
    /// Daemon: write the active profile's lighting again.
    Resend,
    /// Daemon: list apps with a visible window.
    Apps,
    /// Daemon: blink the keyboard (`make; foxtrot flash`); nothing is stored.
    Flash {
        /// `#rrggbb`; white without it.
        colour: Option<String>,
    },
    /// Daemon: stop it.
    Stop,
    /// Read the per-key colour bank.
    ReadColours,
    /// Switch to per-key mode and paint every key one colour (onboard).
    Fill {
        colour: String,
        #[arg(long, default_value_t = 5)]
        brightness: u8,
    },
    /// Set individual keys by name or LED index (`W=ff0000 39=00ff00`) on top of the current bank (onboard).
    Keys { assignments: Vec<String> },
    /// Repeatedly read the displayed colour of keys (diagnostics; read-only).
    Sample {
        /// Keys by name or LED index.
        #[arg(default_values_t = vec!["Esc".to_string()])]
        keys: Vec<String>,
        #[arg(long, default_value_t = 3.0)]
        seconds: f64,
    },
    /// Select the per-key (custom) mode.
    Custom {
        #[arg(default_value_t = 5)]
        brightness: u8,
    },
    /// Set a global lighting effect by name (`static`, `breath`, ...) or mode number (onboard).
    Effect {
        effect: String,
        #[arg(long, default_value = "ffffff")]
        colour: String,
        #[arg(long)]
        colourful: bool,
        #[arg(long, default_value_t = 5)]
        brightness: u8,
        #[arg(long, default_value_t = 3)]
        speed: u8,
        /// right | left (horizontal effects), up | down (vertical effects).
        #[arg(long)]
        direction: Option<String>,
    },
    /// Show one live frame of a single colour (direct mode, not stored).
    Direct {
        colour: String,
        /// Repeat the frame for this many seconds and report the frame rate.
        #[arg(long, default_value_t = 0)]
        seconds: u64,
    },
    /// Light keys one by one in direct mode to verify the LED map.
    Walk {
        #[arg(long, default_value_t = 400)]
        ms: u64,
    },
    /// Onboard sleep: the keyboard's own idle timeout (`off`, `3`, `5`, `30`
    /// minutes). Writes the whole settings page with the vendor defaults
    /// (no key locks, Fn switch off, key response 2).
    Sleep { minutes: String },
    /// Disable a key on a layer (`--layer fn`), or restore it with `--default`.
    Remap {
        key: String,
        #[arg(long, default_value = "base")]
        layer: String,
        #[arg(long)]
        default: bool,
    },
}

fn daemon_request(cmd: &Cmd) -> Result<Option<Request>> {
    Ok(Some(match cmd {
        Cmd::Status => Request::Status,
        Cmd::Profiles => Request::ListProfiles,
        Cmd::Activate { name } => Request::Activate { name: name.clone() },
        Cmd::Auto => Request::Auto,
        Cmd::Resend => Request::Resend,
        Cmd::Apps => Request::RunningApps,
        Cmd::Flash { colour } => Request::Flash {
            colour: colour.as_deref().map(parse_rgb).transpose()?,
        },
        Cmd::Stop => Request::Shutdown,
        _ => return Ok(None),
    }))
}

fn print_response(r: Response) -> Result<()> {
    match r {
        Response::Ok => out!("ok"),
        Response::Error { message } => bail!("daemon: {message}"),
        Response::Status(s) => {
            out!("foxtrotd {}", s.version);
            out!(
                "keyboard:   {}",
                if s.connected {
                    "connected"
                } else {
                    "not connected"
                }
            );
            out!(
                "profile:    {}{}",
                s.active_profile.as_deref().unwrap_or("-"),
                if s.pinned { " (pinned)" } else { "" }
            );
            out!("foreground: {}", s.foreground_app.as_deref().unwrap_or("-"));
            if s.dark {
                out!("backlight:  off (lights-off rule)");
            }
            if let Some(e) = s.last_error {
                out!("last error: {e}");
            }
        }
        Response::Profiles { names } | Response::Apps { names } => {
            for n in names {
                out!("{n}");
            }
        }
        Response::Profile { profile } => out!("{}", profile.to_toml()?),
        Response::Settings { settings } => out!("{settings:?}"),
        Response::Colours { colours } => {
            for (i, c) in colours {
                out!("{i:3}  {}", c.to_hex());
            }
        }
    }
    Ok(())
}

fn parse_rgb(s: &str) -> Result<Rgb> {
    Ok(Rgb::from_hex(s)?)
}

fn main() {
    let cli = Cli::parse();
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(&cli.log))
        .with_writer(std::io::stderr)
        .init();
    if let Err(e) = run(cli) {
        // A closed stdout (`foxtrot sample | head`) is not an error. Windows
        // reports it as ERROR_NO_DATA (232).
        let broken_pipe = e
            .chain()
            .filter_map(|c| c.downcast_ref::<std::io::Error>())
            .any(|io| {
                io.kind() == std::io::ErrorKind::BrokenPipe || io.raw_os_error() == Some(232)
            });
        if broken_pipe {
            return;
        }
        let _ = writeln!(std::io::stderr(), "error: {e:#}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    if let Some(req) = daemon_request(&cli.cmd)? {
        let mut client = Client::connect()?;
        return print_response(client.call(&req)?);
    }
    if !cli.mock && !matches!(cli.cmd, Cmd::List) && Client::connect().is_ok() {
        bail!(
            "foxtrotd is running and owns the keyboard; use `foxtrot stop` first or the daemon commands"
        );
    }
    if let Cmd::List = cli.cmd {
        let api = hidapi::HidApi::new()?;
        let list = HidIo::list(&api);
        if list.is_empty() {
            out!("no keyboard found");
        }
        for d in list {
            out!(
                "{:04x}  fw {:#06x}  {}  {}",
                d.pid,
                d.firmware,
                d.product.unwrap_or_default(),
                d.path
            );
        }
        return Ok(());
    }
    let layout = Layout::foxtrot()?;
    if cli.mock {
        let mut dev = Foxtrot::new(MockIo::new(), Timing::NONE);
        execute(&mut dev, &layout, cli.cmd)?;
        out!("(mock) {} reports written", dev.io().written.len());
        Ok(())
    } else {
        let api = hidapi::HidApi::new()?;
        let (io, info) = HidIo::open_first(&api)?;
        tracing::info!(?info, "opened");
        let mut timing = Timing::VENDOR;
        if let Some(ms) = cli.fast_delay {
            timing.fast_delay = Duration::from_millis(ms);
        }
        if let Some(ms) = cli.cmd_delay {
            timing.cmd_delay = Duration::from_millis(ms);
        }
        if let Some(ms) = cli.reply_delay {
            timing.reply_delay = Duration::from_millis(ms);
        }
        if let Some(ms) = cli.chunk_delay {
            timing.fast_chunk_delay = Duration::from_millis(ms);
        }
        let mut dev = Foxtrot::new(io, timing);
        if !cli.no_resync {
            dev.resync()?;
            std::thread::sleep(Duration::from_millis(cli.settle));
        }
        execute(&mut dev, &layout, cli.cmd)
    }
}

fn execute<IO: FeatureIo>(dev: &mut Foxtrot<IO>, layout: &Layout, cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::List
        | Cmd::Status
        | Cmd::Profiles
        | Cmd::Activate { .. }
        | Cmd::Auto
        | Cmd::Resend
        | Cmd::Apps
        | Cmd::Flash { .. }
        | Cmd::Stop => {}
        Cmd::ReadColours => {
            for (idx, c) in dev.read_colour_bank()? {
                let Some(key) = layout.by_light(idx) else {
                    continue;
                };
                let name = key.name.as_str();
                out!("{idx:3}  {name:10}  #{:02X}{:02X}{:02X}", c.r, c.g, c.b);
            }
        }
        Cmd::Fill { colour, brightness } => {
            let c = parse_rgb(&colour)?;
            let bank: Vec<_> = layout.lights().map(|i| (i, c)).collect();
            dev.set_custom_mode(brightness)?;
            dev.write_colour_bank(&bank)?;
            out!("ok");
        }
        Cmd::Keys { assignments } => {
            let mut bank: Vec<_> = dev
                .read_colour_bank_unscaled()?
                .into_iter()
                .filter(|(i, _)| layout.by_light(*i).is_some())
                .collect();
            for a in &assignments {
                let (name, col) = a
                    .split_once('=')
                    .with_context(|| format!("expected KEY=RRGGBB, got {a}"))?;
                let key = match name.parse::<u8>() {
                    Ok(idx) => layout.by_light(idx),
                    Err(_) => layout.by_name(name),
                }
                .with_context(|| format!("unknown key {name}"))?;
                let c = parse_rgb(col)?;
                match bank.iter_mut().find(|(i, _)| *i == key.light_index) {
                    Some(e) => e.1 = c,
                    None => bank.push((key.light_index, c)),
                }
            }
            dev.write_colour_bank(&bank)?;
            out!("ok");
        }
        Cmd::Custom { brightness } => {
            dev.set_custom_mode(brightness)?;
            out!("ok");
        }
        Cmd::Sample { keys, seconds } => {
            let mut wanted = Vec::new();
            for k in &keys {
                let key = match k.parse::<u8>() {
                    Ok(idx) => layout.by_light(idx),
                    Err(_) => layout.by_name(k),
                }
                .with_context(|| format!("unknown key {k}"))?;
                wanted.push(key.light_index);
            }
            let t0 = std::time::Instant::now();
            while t0.elapsed().as_secs_f64() < seconds {
                let bank = dev.read_colour_bank()?;
                let t = t0.elapsed().as_secs_f64();
                let cols: Vec<String> = wanted
                    .iter()
                    .map(|i| {
                        bank.iter()
                            .find(|(j, _)| j == i)
                            .map_or("-------".to_string(), |(_, c)| {
                                format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
                            })
                    })
                    .collect();
                out!("{t:7.3}  {}", cols.join(" "));
            }
        }
        Cmd::Effect {
            effect,
            colour,
            colourful,
            brightness,
            speed,
            direction,
        } => {
            let found = foxtrot_core::effects::by_id(&effect).or_else(|| {
                effect
                    .parse::<u8>()
                    .ok()
                    .and_then(foxtrot_core::effects::by_mode)
            });
            let Some(found) = found else {
                let names: Vec<_> = foxtrot_core::effects::EFFECTS
                    .iter()
                    .map(|e| e.id)
                    .collect();
                bail!("unknown effect {effect}; one of {}", names.join(", "));
            };
            let mode = found.mode;
            let direction = match direction {
                Some(d) => {
                    let d = Direction::parse(&d)
                        .with_context(|| format!("direction {d}: use right, left, up or down"))?;
                    if !d.allowed(found.caps) {
                        tracing::warn!(
                            ?d,
                            effect = found.id,
                            "the vendor never sends this direction for this effect"
                        );
                    }
                    d
                }
                None if found.caps.has(Caps::VERTICAL) => Direction::Down,
                None => Direction::Right,
            }
            .byte();
            if brightness < MIN_VISIBLE_BRIGHTNESS {
                tracing::warn!(brightness, "brightness below 2 renders dark");
            }
            let l = Lighting {
                mode,
                color: parse_rgb(&colour)?,
                colorful: colourful,
                brightness,
                speed,
                direction,
            };
            dev.set_lighting(&l)?;
            out!("ok");
        }
        Cmd::Direct { colour, seconds } => {
            let c = parse_rgb(&colour)?;
            let frame: Vec<_> = layout.lights().map(|i| (i, c)).collect();
            let start = Instant::now();
            let mut frames = 0u32;
            loop {
                dev.direct_frame(&frame)?;
                frames += 1;
                if start.elapsed() >= Duration::from_secs(seconds) {
                    break;
                }
            }
            let secs = start.elapsed().as_secs_f64();
            out!(
                "{frames} frame(s) in {secs:.2} s ({:.1} fps)",
                f64::from(frames) / secs.max(1e-9)
            );
        }
        Cmd::Walk { ms } => {
            for key in &layout.keys {
                let frame: Vec<_> = layout
                    .lights()
                    .map(|i| {
                        (
                            i,
                            if i == key.light_index {
                                Rgb::new(255, 255, 255)
                            } else {
                                Rgb::new(0, 0, 40)
                            },
                        )
                    })
                    .collect();
                dev.direct_frame(&frame)?;
                out!("{:3} {}", key.light_index, key.name);
                std::thread::sleep(Duration::from_millis(ms));
            }
        }
        Cmd::Sleep { minutes } => {
            let sleep_code = match minutes.as_str() {
                "off" | "0" => 0,
                "3" => 1,
                "5" => 2,
                "30" => 3,
                other => bail!("sleep must be off, 3, 5 or 30, got {other}"),
            };
            dev.write_settings(&Settings {
                sleep_code,
                ..Settings::VENDOR_DEFAULT
            })?;
            out!("ok (sleep code {sleep_code})");
        }
        Cmd::Remap {
            key,
            layer,
            default,
        } => {
            let k = layout
                .by_name(&key)
                .with_context(|| format!("unknown key {key}"))?;
            let layer = match layer.as_str() {
                "base" => Layer::Base,
                "fn" => Layer::Fn,
                other => bail!("layer must be base or fn, got {other}"),
            };
            let action = if default {
                KeyAction::Default
            } else {
                KeyAction::Disabled
            };
            dev.write_keymap(layer, &[(k.key_index, action)])?;
            out!("ok (slot {}; other slots reset to default)", k.key_index);
        }
    }
    Ok(())
}
