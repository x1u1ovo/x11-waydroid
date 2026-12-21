//! waydroid-x11: run the Waydroid session on X11.
//!
//! Waydroid's session manager needs a Wayland socket (it bind-mounts it into
//! the container as `/run/xdg/wayland-0`). On an X11 desktop there is none.
//! This tool makes the same display decision as
//! `tools/actions/session_manager.py` (ported to Rust with rust-anything in
//! `waydroid-display-rs`), and when there is no Wayland socket but an X11
//! display it starts a nested Weston with the x11 backend, then runs the
//! session against that socket.
//!
//! The running Waydroid session is never touched: if `id.waydro.Session` is
//! already on the bus the tool does nothing.

use serde_json::{json, Value};
use std::env;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use waydroid_display_rs::port;

const WAYDROID_CFG: &str = "/var/lib/waydroid/waydroid.cfg";
const DEFAULT_SOCKET: &str = "waydroid-x11-0";
const DEFAULT_TIMEOUT_SECS: u64 = 10;

const USAGE: &str = "\
waydroid-x11 - run the Waydroid session on X11

USAGE:
    waydroid-x11 [OPTIONS] [-- COMMAND [ARGS...]]

The session uses the existing Wayland socket when there is one. Otherwise,
when DISPLAY is set, a nested Weston (x11-backend.so, kiosk-shell) sized to
Waydroid's display is started and the session runs against its Wayland
socket. Without a Wayland socket and without DISPLAY it fails with the same
message waydroid prints.

OPTIONS:
    --width <N>       nested Weston width in pixels       [default: persist.waydroid.width]
    --height <N>      nested Weston height in pixels      [default: persist.waydroid.height]
    --socket <NAME>   nested Weston socket name           [default: waydroid-x11-0]
    --timeout <SECS>  how long to wait for that socket    [default: 10]
    --dry-run         print the plan as JSON and exit
    --verbose         show the nested Weston log
    -h, --help        print this help
    -V, --version     print the version

COMMAND defaults to `waydroid session start`.
";

#[derive(Debug, Clone)]
struct Options {
    width: Option<u32>,
    height: Option<u32>,
    socket: String,
    timeout: u64,
    dry_run: bool,
    verbose: bool,
    command: Vec<String>,
}

fn parse_args() -> Result<Options, String> {
    let mut opts = Options {
        width: None,
        height: None,
        socket: DEFAULT_SOCKET.to_string(),
        timeout: DEFAULT_TIMEOUT_SECS,
        dry_run: false,
        verbose: false,
        command: Vec::new(),
    };
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                std::process::exit(0);
            }
            "-V" | "--version" => {
                println!("waydroid-x11 {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "--dry-run" => opts.dry_run = true,
            "--verbose" => opts.verbose = true,
            "--width" => {
                opts.width = Some(
                    next_value(&mut args, "--width")?
                        .parse()
                        .map_err(|_| "--width needs a number".to_string())?,
                );
            }
            "--height" => {
                opts.height = Some(
                    next_value(&mut args, "--height")?
                        .parse()
                        .map_err(|_| "--height needs a number".to_string())?,
                );
            }
            "--socket" => opts.socket = next_value(&mut args, "--socket")?,
            "--timeout" => {
                opts.timeout = next_value(&mut args, "--timeout")?
                    .parse()
                    .map_err(|_| "--timeout needs a number of seconds".to_string())?;
            }
            "--" => {
                opts.command = args.collect();
                break;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown option: {other}"));
            }
            other => {
                opts.command = std::iter::once(other.to_string()).chain(args).collect();
                break;
            }
        }
    }
    if opts.command.is_empty() {
        opts.command = vec![
            "waydroid".to_string(),
            "session".to_string(),
            "start".to_string(),
        ];
    }
    Ok(opts)
}

fn next_value(args: &mut impl Iterator<Item = String>, name: &str) -> Result<String, String> {
    args.next()
        .ok_or_else(|| format!("{name} needs a value"))
}

/// The environment value as the port expects it: `None` when unset.
fn env_value(name: &str) -> Value {
    match env::var(name) {
        Ok(v) => Value::String(v),
        Err(_) => Value::Null,
    }
}

/// Is there a Wayland socket the session can actually use?
///
/// A stale socket file left behind by a compositor that has gone away (for
/// example after logging out of a Wayland session and into an X11 one) still
/// passes `Path::exists()`. Only a socket that accepts a connection is a
/// usable Wayland display.
fn wayland_socket_exists(wayland_display: &Value, xdg_runtime_dir: &Value) -> bool {
    let display = match port::session_wayland_display(wayland_display.clone()) {
        Ok(v) => v.get(0).cloned().unwrap_or(Value::Null),
        Err(_) => return false,
    };
    match port::wayland_socket_path(display, xdg_runtime_dir.clone()) {
        Ok(Value::String(path)) => socket_alive(&path),
        _ => false,
    }
}

/// Does anything listen on this Unix socket?
fn socket_alive(path: &str) -> bool {
    std::os::unix::net::UnixStream::connect(path).is_ok()
}

/// Is a Waydroid session already on the session bus?
fn waydroid_session_running() -> bool {
    Command::new("busctl")
        .args(["--user", "status", "id.waydro.Session"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// The Android display size from waydroid.cfg (persist.waydroid.width/height).
/// The nested Weston output has to match it: Waydroid's hwcomposer attaches a
/// buffer of exactly that size.
fn waydroid_display_size() -> (Value, Value) {
    let mut width = Value::Null;
    let mut height = Value::Null;
    if let Ok(text) = std::fs::read_to_string(WAYDROID_CFG) {
        for line in text.lines() {
            if let Some((key, value)) = line.split_once('=') {
                let key = key.trim();
                let value = Value::String(value.trim().to_string());
                if key == "persist.waydroid.width" {
                    width = value;
                } else if key == "persist.waydroid.height" {
                    height = value;
                }
            }
        }
    }
    (width, height)
}

/// The weston output size: --width/--height, else Waydroid's display size.
fn weston_size(opts: &Options) -> (Value, Value) {
    let (cfg_width, cfg_height) = waydroid_display_size();
    let width = match opts.width {
        Some(w) => json!(w),
        None => cfg_width,
    };
    let height = match opts.height {
        Some(h) => json!(h),
        None => cfg_height,
    };
    match port::display_size(width, height) {
        Ok(v) => (
            v.get(0).cloned().unwrap_or(json!(480)),
            v.get(1).cloned().unwrap_or(json!(960)),
        ),
        Err(_) => (json!(480), json!(960)),
    }
}

fn plan_value(plan: &Value, key: &str) -> String {
    plan.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn main() {
    let opts = match parse_args() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("waydroid-x11: {e}\n\n{USAGE}");
            std::process::exit(2);
        }
    };

    let wayland_display = env_value("WAYLAND_DISPLAY");
    let xdg_runtime_dir = env_value("XDG_RUNTIME_DIR");
    let x11_display = env_value("DISPLAY");

    let socket_exists = wayland_socket_exists(&wayland_display, &xdg_runtime_dir);
    let plan = match port::plan_session_display(
        wayland_display.clone(),
        xdg_runtime_dir.clone(),
        x11_display.clone(),
        Value::Bool(socket_exists),
    ) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("waydroid-x11: {e}");
            std::process::exit(1);
        }
    };

    let action = plan_value(&plan, "action");
    let running = waydroid_session_running();

    let weston_argv = match action.as_str() {
        "weston" => match port::weston_command(
            json!(opts.socket),
            weston_size(&opts).0,
            weston_size(&opts).1,
        ) {
            Ok(v) => v.as_array().cloned().unwrap_or_default(),
            Err(e) => {
                eprintln!("waydroid-x11: {e}");
                std::process::exit(1);
            }
        },
        _ => Vec::new(),
    };

    if opts.dry_run {
        println!(
            "{}",
            json!({
                "plan": plan,
                "weston_command": weston_argv,
                "command": opts.command,
                "waydroid_session_running": running,
            })
        );
        return;
    }

    if action == "error" {
        eprintln!("{}", plan_value(&plan, "message"));
        std::process::exit(1);
    }

    // Never disturb a session that is already running.
    if running {
        eprintln!(
            "waydroid-x11: a Waydroid session is already running (id.waydro.Session); nothing to do"
        );
        return;
    }

    let exit = match action.as_str() {
        "use" => run_command(&opts.command, &[]),
        "weston" => run_with_weston(&opts, &plan, &weston_argv),
        other => {
            eprintln!("waydroid-x11: unexpected plan action '{other}'");
            1
        }
    };
    std::process::exit(exit);
}

/// Run the session command, optionally with extra environment variables.
fn run_command(command: &[String], envs: &[(&str, &str)]) -> i32 {
    let mut cmd = Command::new(&command[0]);
    cmd.args(&command[1..]);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    match cmd.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => {
            eprintln!("waydroid-x11: cannot run '{}': {e}", command[0]);
            1
        }
    }
}

/// Start the nested Weston, wait for its socket, run the session on it, and
/// stop Weston again when the session ends.
fn run_with_weston(opts: &Options, plan: &Value, weston_argv: &[Value]) -> i32 {
    let socket_path = plan_value(plan, "socket_path");
    let socket_name = plan_value(plan, "wayland_display");

    let argv: Vec<String> = weston_argv
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    if argv.is_empty() {
        eprintln!("waydroid-x11: empty weston command");
        return 1;
    }

    let mut weston = Command::new(&argv[0]);
    weston.args(&argv[1..]);
    weston.stdin(Stdio::null());
    if opts.verbose {
        weston.stdout(Stdio::inherit());
        weston.stderr(Stdio::inherit());
    } else {
        weston.stdout(Stdio::null());
        weston.stderr(Stdio::null());
    }
    let mut weston = match weston.spawn() {
        Ok(child) => child,
        Err(e) => {
            eprintln!("waydroid-x11: cannot start weston: {e}");
            return 1;
        }
    };

    // Wait until the nested compositor listens on its socket.
    let deadline = Instant::now() + Duration::from_secs(opts.timeout);
    loop {
        if Path::new(&socket_path).exists() {
            break;
        }
        if let Ok(Some(status)) = weston.try_wait() {
            eprintln!("waydroid-x11: weston exited before its socket appeared ({status})");
            return 1;
        }
        if Instant::now() >= deadline {
            eprintln!(
                "waydroid-x11: timed out waiting for the weston socket '{socket_path}'"
            );
            stop_weston(&mut weston);
            return 1;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    let code = run_command(&opts.command, &[("WAYLAND_DISPLAY", &socket_name)]);
    stop_weston(&mut weston);
    code
}

/// Ask the nested Weston to exit, and make sure it did.
fn stop_weston(weston: &mut std::process::Child) {
    unsafe {
        libc::kill(weston.id() as i32, libc::SIGTERM);
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match weston.try_wait() {
            Ok(Some(_)) => return,
            _ if Instant::now() >= deadline => break,
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    let _ = weston.kill();
    let _ = weston.wait();
}
