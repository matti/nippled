mod evdev;
mod hid;
mod state;

use std::env;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use evdev::{BTN_TOUCH, EV_ABS, EV_KEY, EV_REL, EvdevReader, discover_inputs, poll_two};
use hid::{DEFAULT_ZONE_REPORT_ID, SenselHid, find_sensel_hidraw};
use state::{Action, Config, Controller, Event, SwitchTiming, ZoneMode};

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_signal(_sig: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

fn install_signal_handlers() {
    unsafe {
        libc::signal(
            libc::SIGINT,
            handle_signal as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGTERM,
            handle_signal as *const () as libc::sighandler_t,
        );
    }
}

fn print_help() {
    println!(
        "\
nippled {} - dynamic TrackPoint button zone daemon for Sensel haptic touchpads

USAGE:
    nippled <COMMAND> [OPTIONS]

COMMANDS:
    run             Run the daemon (disables top zone until TrackPoint is used)
    status, check   Verify devices, permissions, and current top-zone state
    dump            Read and print Sensel HID feature registers
    set <on|off>    Manually enable or disable the top TrackPoint button zone

OPTIONS:
    --on-lift             Switch back to touchpad mode on finger lift instead of touch
    --grace-ms <MS>       Ignore touchpad brushes for MS after TrackPoint activity (default: 250)
    --report-id <ID>      Sensel HID feature report ID for top zone (default: {})
    --hidraw <PATH>       Override auto-detected /dev/hidrawX device
    --no-restore          Do not re-enable top zone when daemon exits
    -v, --verbose         Log mode transitions to stdout
    -h, --help            Print help
    -V, --version         Print version",
        env!("CARGO_PKG_VERSION"),
        DEFAULT_ZONE_REPORT_ID
    );
}

struct CommonOpts {
    hidraw: Option<PathBuf>,
    report_id: u8,
    timing: SwitchTiming,
    grace_ms: u64,
    restore_on_exit: bool,
    verbose: bool,
}

impl Default for CommonOpts {
    fn default() -> Self {
        Self {
            hidraw: None,
            report_id: DEFAULT_ZONE_REPORT_ID,
            timing: SwitchTiming::OnTouch,
            grace_ms: 250,
            restore_on_exit: true,
            verbose: false,
        }
    }
}

fn parse_opts(args: &[String]) -> Result<(CommonOpts, Vec<String>), String> {
    let mut opts = CommonOpts::default();
    let mut positional = Vec::new();
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "--on-lift" => opts.timing = SwitchTiming::OnLift,
            "--no-restore" => opts.restore_on_exit = false,
            "-v" | "--verbose" => opts.verbose = true,
            "--grace-ms" => {
                i += 1;
                let v = args.get(i).ok_or("--grace-ms requires a value")?;
                opts.grace_ms = v
                    .parse()
                    .map_err(|_| format!("invalid --grace-ms value: {v}"))?;
            }
            "--report-id" => {
                i += 1;
                let v = args.get(i).ok_or("--report-id requires a value")?;
                opts.report_id = v
                    .parse()
                    .map_err(|_| format!("invalid --report-id value: {v}"))?;
            }
            "--hidraw" => {
                i += 1;
                let v = args.get(i).ok_or("--hidraw requires a path")?;
                opts.hidraw = Some(PathBuf::from(v));
            }
            arg if arg.starts_with('-') => {
                return Err(format!("unknown option: {arg}"));
            }
            arg => positional.push(arg.to_string()),
        }
        i += 1;
    }

    Ok((opts, positional))
}

fn open_hid(opts: &CommonOpts) -> io::Result<SenselHid> {
    let path = match &opts.hidraw {
        Some(p) => p.clone(),
        None => find_sensel_hidraw()?.path,
    };
    SenselHid::open(path)
}

fn cmd_status(opts: &CommonOpts) -> io::Result<()> {
    let hid_info = match &opts.hidraw {
        Some(p) => hid::HidrawInfo {
            path: p.clone(),
            hid_id: String::from("(override)"),
            hid_name: String::from("(override)"),
        },
        None => find_sensel_hidraw()?,
    };
    println!(
        "HID device:   {} ({} / {})",
        hid_info.path.display(),
        hid_info.hid_name,
        hid_info.hid_id
    );

    let inputs = discover_inputs()?;
    println!(
        "TrackPoint:   {} ({})",
        inputs.trackpoint.path.display(),
        inputs.trackpoint.name
    );
    println!(
        "Touchpad:     {} ({})",
        inputs.touchpad.path.display(),
        inputs.touchpad.name
    );

    let dev = SenselHid::open(&hid_info.path)?;
    let mode = dev.get_zone_mode(opts.report_id)?;
    println!(
        "Zone state:   {} (ID {} = {})",
        mode.as_str(),
        opts.report_id,
        mode.feature_value()
    );

    // Also verify evdev read permissions.
    EvdevReader::open(&inputs.trackpoint.path)?;
    EvdevReader::open(&inputs.touchpad.path)?;
    println!("Permissions:  ok");
    Ok(())
}

fn cmd_dump(opts: &CommonOpts) -> io::Result<()> {
    let dev = open_hid(opts)?;
    println!("Device: {}", dev.path().display());
    dev.dump_features();
    Ok(())
}

fn cmd_set(opts: &CommonOpts, val: &str) -> Result<(), String> {
    let mode = match val {
        "on" | "1" | "trackpoint" => ZoneMode::TrackPoint,
        "off" | "0" | "touchpad" => ZoneMode::Touchpad,
        other => return Err(format!("expected 'on' or 'off', got '{other}'")),
    };
    let dev = open_hid(opts).map_err(|e| format!("failed to open hidraw: {e}"))?;
    dev.set_zone_mode(opts.report_id, mode)
        .map_err(|e| format!("failed to write feature report {}: {e}", opts.report_id))?;
    let readback = dev
        .get_zone_mode(opts.report_id)
        .map_err(|e| format!("failed to read back feature report {}: {e}", opts.report_id))?;
    println!(
        "Set {} ID {} -> {} ({})",
        dev.path().display(),
        opts.report_id,
        readback.feature_value(),
        readback.as_str()
    );
    Ok(())
}

fn wall_clock_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn apply_zone(hid: &mut SenselHid, opts: &CommonOpts, mode: ZoneMode, reason: &str) {
    if let Err(err) = hid.set_zone_mode(opts.report_id, mode) {
        eprintln!("nippled: write failed ({err}), attempting to reopen hidraw");
        if let Ok(reopened) = open_hid(opts) {
            *hid = reopened;
            if let Err(err2) = hid.set_zone_mode(opts.report_id, mode) {
                eprintln!("nippled: retry write failed: {err2}");
                return;
            }
        } else {
            return;
        }
    }
    if opts.verbose {
        println!(
            "[{reason}] ID {} = {} ({})",
            opts.report_id,
            mode.feature_value(),
            mode.as_str()
        );
    }
}

fn cmd_run(opts: &CommonOpts) -> io::Result<()> {
    install_signal_handlers();

    let mut hid = open_hid(opts)?;
    let inputs = discover_inputs()?;
    let trk = EvdevReader::open(&inputs.trackpoint.path)?;
    let tp = EvdevReader::open(&inputs.touchpad.path)?;

    let mut ctrl = Controller::new(Config {
        timing: opts.timing,
        trackpoint_grace_ms: opts.grace_ms,
    });

    if opts.verbose {
        println!(
            "nippled: hid={}, trackpoint={}, touchpad={}",
            hid.path().display(),
            inputs.trackpoint.path.display(),
            inputs.touchpad.path.display()
        );
    }

    apply_zone(&mut hid, opts, ctrl.mode(), "start");

    let start = Instant::now();
    let mut prev_mono_ms = 0u64;
    let mut prev_wall_ms = wall_clock_ms();
    let mut buf = Vec::with_capacity(32);

    while !STOP.load(Ordering::SeqCst) {
        let (trk_ready, tp_ready) = poll_two(trk.raw_fd(), tp.raw_fd(), 500)?;
        let now_ms = start.elapsed().as_millis() as u64;
        let wall_ms = wall_clock_ms();

        // Detect suspend/resume by wall-clock jumping ahead of monotonic clock.
        let mono_delta = now_ms.saturating_sub(prev_mono_ms);
        let wall_delta = wall_ms.saturating_sub(prev_wall_ms);
        if wall_delta > mono_delta.saturating_add(3_000)
            && let Action::SetZone(mode) = ctrl.handle(Event::SystemResume)
        {
            apply_zone(&mut hid, opts, mode, "resume");
        }
        prev_mono_ms = now_ms;
        prev_wall_ms = wall_ms;

        if trk_ready {
            trk.drain_events(&mut buf)?;
            for ev in &buf {
                let action = match ev.type_ {
                    EV_REL => ctrl.handle(Event::TrackPointMotion { now_ms }),
                    EV_KEY => ctrl.handle(Event::TrackPointButton {
                        code: ev.code,
                        pressed: ev.value != 0,
                        now_ms,
                    }),
                    _ => Action::None,
                };
                if let Action::SetZone(mode) = action {
                    apply_zone(&mut hid, opts, mode, "trackpoint");
                }
            }
        }

        if tp_ready {
            tp.drain_events(&mut buf)?;
            for ev in &buf {
                let action = match ev.type_ {
                    EV_KEY if ev.code == BTN_TOUCH => ctrl.handle(Event::TouchpadTouch {
                        pressed: ev.value != 0,
                        now_ms,
                    }),
                    EV_ABS => ctrl.handle(Event::TouchpadMotion { now_ms }),
                    _ => Action::None,
                };
                if let Action::SetZone(mode) = action {
                    apply_zone(&mut hid, opts, mode, "touchpad");
                }
            }
        }
    }

    if opts.restore_on_exit {
        apply_zone(&mut hid, opts, ZoneMode::TrackPoint, "exit");
    }

    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_help();
        return ExitCode::SUCCESS;
    }
    if matches!(args[0].as_str(), "-V" | "--version") {
        println!("nippled {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    let cmd = args[0].as_str();
    let (opts, positional) = match parse_opts(&args[1..]) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };

    let result: Result<(), String> = match cmd {
        "run" => cmd_run(&opts).map_err(|e| e.to_string()),
        "status" | "check" => cmd_status(&opts).map_err(|e| e.to_string()),
        "dump" => cmd_dump(&opts).map_err(|e| e.to_string()),
        "set" => match positional.first() {
            Some(val) => cmd_set(&opts, val),
            None => Err("usage: nippled set <on|off>".to_string()),
        },
        other => Err(format!("unknown command: {other} (try --help)")),
    };

    if let Err(err) = result {
        eprintln!("nippled: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
