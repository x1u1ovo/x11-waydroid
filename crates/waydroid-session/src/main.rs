//! waydroid-session — the Waydroid session manager, in Rust.
//!
//! Port of `tools/actions/session_manager.py` (rust-anything layer 1): claims
//! `id.waydro.Session`, decides the Wayland display (the ported
//! `plan_session_display`, with the nested Weston fallback for X11), asks the
//! container service to start the container, runs the Python services helper
//! (user manager, clipboard, notifications) and serves
//! `id.waydro.SessionManager.Stop`.

use serde_json::Value;
use std::collections::HashMap;
use std::env;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use waydroid_display_rs::port;

const WAYDROID_CFG: &str = "/var/lib/waydroid/waydroid.cfg";
const SESSION_BUS_NAME: &str = "id.waydro.Session";
const CONTAINER_BUS_NAME: &str = "id.waydro.Container";
const CONTAINER_PATH: &str = "/ContainerManager";
const CONTAINER_IFACE: &str = "id.waydro.ContainerManager";
const SESSION_PATH: &str = "/SessionManager";
const SERVICES_MODULE: &str = "tools.session_services";
const WAYDROID_PYTHON_PATH: &str = "/usr/lib/waydroid";

const USAGE: &str = "\
waydroid-session — the Waydroid session manager

USAGE:
    waydroid-session start [--background true|false] [--on-unlock PROGRAM [ARGS...]]

The display decision is the rust-anything port of tools/helpers/display.py:
an existing Wayland socket is used, otherwise a nested Weston (x11 backend)
is started when DISPLAY is set. The session is served on id.waydro.Session
(Stop on id.waydro.SessionManager).
";

fn now_hms() -> String {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
    }
}

fn log(msg: &str) {
    println!("[{}] {}", now_hms(), msg);
}

fn log_error(msg: &str) {
    println!("[{}] {}", now_hms(), msg);
}

struct Opts {
    background: bool,
    on_unlock: Vec<String>,
}

fn parse_args() -> Opts {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut opts = Opts {
        background: true,
        on_unlock: Vec::new(),
    };
    let mut i = 0;
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        std::process::exit(0);
    }
    if i < args.len() && args[i] == "start" {
        i += 1;
    }
    while i < args.len() {
        match args[i].as_str() {
            "--background" => {
                i += 1;
                opts.background = args.get(i).map(|s| s != "false").unwrap_or(true);
                i += 1;
            }
            "--on-unlock" => {
                opts.on_unlock = args[i + 1..].to_vec();
                break;
            }
            other => {
                eprintln!("waydroid-session: unknown option: {other}\n\n{USAGE}");
                std::process::exit(2);
            }
        }
    }
    opts
}

/// The environment value as the port expects it: `"None"` when unset
/// (str(os.environ.get(...)) in the original).
fn env_or_none(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| "None".to_string())
}

fn user_entry(uid: u32) -> (String, String) {
    if let Ok(text) = std::fs::read_to_string("/etc/passwd") {
        for line in text.lines() {
            let f: Vec<&str> = line.split(':').collect();
            if f.len() >= 6 && f[2].parse::<u32>().ok() == Some(uid) {
                return (f[0].to_string(), f[5].to_string());
            }
        }
    }
    (
        env::var("USER").unwrap_or_default(),
        env::var("HOME").unwrap_or_default(),
    )
}

fn socket_alive(path: &str) -> bool {
    std::os::unix::net::UnixStream::connect(path).is_ok()
}

fn which(program: &str) -> bool {
    env::var("PATH")
        .map(|p| env::split_paths(&p).any(|d| d.join(program).is_file()))
        .unwrap_or(false)
}

/// tools.helpers.props.host_get: `getprop <prop>` on the host.
fn host_get(prop: &str) -> String {
    if which("getprop") {
        Command::new("getprop")
            .arg(prop)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    } else {
        String::new()
    }
}

/// The Android display size from waydroid.cfg (persist.waydroid.width/height).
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
    match port::display_size(width, height) {
        Ok(v) => (
            v.get(0).cloned().unwrap_or(Value::Null),
            v.get(1).cloned().unwrap_or(Value::Null),
        ),
        Err(_) => (Value::Null, Value::Null),
    }
}

/// Ask a child to exit (SIGTERM), then make sure it did.
fn stop_child(child: &mut Child) {
    unsafe {
        libc::kill(child.id() as i32, libc::SIGTERM);
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            _ if Instant::now() >= deadline => break,
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn stop_weston(weston: &mut Child) {
    stop_child(weston);
}

/// Start the nested Weston (x11 backend) for a 'weston' plan and wait for its
/// socket. Returns None on failure.
fn start_weston(plan: &Value) -> Option<Child> {
    let socket_name = plan.get("wayland_display")?.as_str()?.to_string();
    let socket_path = plan.get("socket_path")?.as_str()?.to_string();
    let (width, height) = waydroid_display_size();
    let argv = port::weston_command(Value::String(socket_name), width, height).ok()?;
    let argv: Vec<String> = argv
        .as_array()?
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();

    log(&format!(
        "Starting nested Weston on X11 display {}",
        plan.get("x11_display").and_then(Value::as_str).unwrap_or("")
    ));
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if Path::new(&socket_path).exists() {
            return Some(child);
        }
        if let Ok(Some(_)) = child.try_wait() {
            log_error("weston exited before its socket appeared");
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    log_error(&format!(
        "timed out waiting for the weston socket '{socket_path}'"
    ));
    stop_weston(&mut child);
    None
}

/// The D-Bus object on id.waydro.Session: `Stop()`.
struct SessionManager {
    stop: Arc<AtomicBool>,
}

#[zbus::interface(name = "id.waydro.SessionManager")]
impl SessionManager {
    #[zbus(name = "Stop")]
    fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn stop_container(quit_session: bool) {
    let result = (|| -> zbus::Result<()> {
        let conn = zbus::blocking::Connection::system()?;
        let proxy = zbus::blocking::Proxy::new(
            &conn,
            CONTAINER_BUS_NAME,
            CONTAINER_PATH,
            CONTAINER_IFACE,
        )?;
        proxy.call::<_, _, ()>("Stop", &(quit_session,))
    })();
    if let Err(e) = result {
        let _ = e; // dbus.DBusException: pass
    }
}

fn main() {
    let opts = parse_args();

    let stop = Arc::new(AtomicBool::new(false));

    // tools.actions.session_manager.start(): connect, serve the object, and
    // claim id.waydro.Session with do_not_queue=True (dbus.service.BusName).
    let conn = match zbus::blocking::connection::Builder::session()
        .and_then(|b| {
            b.serve_at(
                SESSION_PATH,
                SessionManager {
                    stop: stop.clone(),
                },
            )
        })
        .and_then(|b| b.build())
    {
        Ok(c) => c,
        Err(e) => {
            log_error(&format!("cannot connect to the session bus: {e}"));
            std::process::exit(1);
        }
    };
    let reply = conn.request_name_with_flags(
        SESSION_BUS_NAME,
        zbus::fdo::RequestNameFlags::DoNotQueue.into(),
    );
    let owned = matches!(
        reply,
        Ok(zbus::fdo::RequestNameReply::PrimaryOwner) | Ok(zbus::fdo::RequestNameReply::AlreadyOwner)
    );
    if !owned {
        log_error("Session is already running");
        if !opts.on_unlock.is_empty() {
            let _ = Command::new(&opts.on_unlock[0])
                .args(&opts.on_unlock[1..])
                .status();
        }
        std::process::exit(0);
    }

    // session_defaults (tools/config/__init__.py).
    let uid = unsafe { libc::getuid() };
    let gid = unsafe { libc::getgid() };
    let (user_name, home) = user_entry(uid);
    let host_user = env::var("HOME").unwrap_or(home);
    let xdg_data_home = env::var("XDG_DATA_HOME")
        .unwrap_or_else(|_| format!("{host_user}/.local/share"));
    let xdg_runtime_dir = env_or_none("XDG_RUNTIME_DIR");
    let mut pulse_runtime_path = env_or_none("PULSE_RUNTIME_PATH");
    if pulse_runtime_path == "None" {
        pulse_runtime_path = format!("{xdg_runtime_dir}/pulse");
    }
    let waydroid_user_state = format!("{xdg_data_home}/waydroid");
    let waydroid_data = format!("{waydroid_user_state}/data");

    let mut session: HashMap<String, String> = HashMap::new();
    session.insert("user_name".into(), user_name);
    session.insert("user_id".into(), uid.to_string());
    session.insert("group_id".into(), gid.to_string());
    session.insert("host_user".into(), host_user);
    session.insert("pid".into(), std::process::id().to_string());
    session.insert("xdg_data_home".into(), xdg_data_home);
    session.insert("xdg_runtime_dir".into(), xdg_runtime_dir.clone());
    session.insert("wayland_display".into(), env_or_none("WAYLAND_DISPLAY"));
    session.insert("pulse_runtime_path".into(), pulse_runtime_path);
    session.insert("state".into(), "STOPPED".into());
    session.insert("lcd_density".into(), "0".into());
    session.insert("background_start".into(), "true".into());
    session.insert("waydroid_user_state".into(), waydroid_user_state);
    session.insert("waydroid_data".into(), waydroid_data.clone());

    // Display decision: the rust-anything port of tools/helpers/display.py.
    let wayland_env = Value::String(env_or_none("WAYLAND_DISPLAY"));
    let xdg_env = Value::String(xdg_runtime_dir.clone());
    let x11_env = Value::String(env_or_none("DISPLAY"));
    let exists = match port::session_wayland_display(wayland_env.clone()) {
        Ok(v) => match port::wayland_socket_path(v[0].clone(), xdg_env.clone()) {
            Ok(Value::String(p)) => socket_alive(&p),
            _ => false,
        },
        Err(_) => false,
    };
    let plan = match port::plan_session_display(
        wayland_env,
        xdg_env,
        x11_env,
        Value::Bool(exists),
    ) {
        Ok(p) => p,
        Err(e) => {
            log_error(&e);
            std::process::exit(1);
        }
    };
    let action = plan.get("action").and_then(Value::as_str).unwrap_or("");
    if action == "error" {
        log_error(plan.get("message").and_then(Value::as_str).unwrap_or(""));
        std::process::exit(1);
    }
    if plan.get("warning").and_then(Value::as_bool).unwrap_or(false) {
        log_error("WAYLAND_DISPLAY is not set, defaulting to \"wayland-0\"");
    }
    if let Some(d) = plan.get("wayland_display").and_then(Value::as_str) {
        session.insert("wayland_display".into(), d.to_string());
    }

    let mut weston: Option<Child> = None;
    if action == "weston" {
        weston = start_weston(&plan);
        if weston.is_none() {
            std::process::exit(1);
        }
    }

    if !Path::new(&waydroid_data).is_dir() {
        let _ = std::fs::create_dir_all(&waydroid_data);
    }

    // lcd_density: getprop ro.sf.lcd_density, else GRID_UNIT_PX * 20, else 0.
    let mut dpi = host_get("ro.sf.lcd_density");
    if dpi.is_empty() {
        match env::var("GRID_UNIT_PX") {
            Ok(gu) => dpi = (gu.trim().parse::<i64>().unwrap_or(0) * 20).to_string(),
            Err(_) => dpi = "0".to_string(),
        }
    }
    session.insert("lcd_density".into(), dpi);
    session.insert(
        "background_start".into(),
        if opts.background { "true" } else { "false" }.to_string(),
    );

    // ContainerManager.Start(session) on the system bus.
    let started = (|| -> zbus::Result<()> {
        let sys = zbus::blocking::Connection::system()?;
        let proxy = zbus::blocking::Proxy::new(
            &sys,
            CONTAINER_BUS_NAME,
            CONTAINER_PATH,
            CONTAINER_IFACE,
        )?;
        proxy.call::<_, _, ()>("Start", &(session.clone(),))
    })();
    if let Err(e) = started {
        let text = e.to_string();
        let msg = text.lines().last().unwrap_or("WayDroid container is not listening");
        if text.contains("org.freedesktop.DBus.Python") {
            log_error(msg);
        } else {
            log_error("WayDroid container is not listening");
        }
        if let Some(mut w) = weston {
            stop_weston(&mut w);
        }
        std::process::exit(0);
    }

    // The Python services (user manager, clipboard, notifications).
    let session_json = serde_json::to_string(&session).unwrap_or_else(|_| "{}".to_string());
    let helper = Command::new("python3")
        .args(["-m", SERVICES_MODULE, &session_json])
        .env("PYTHONPATH", WAYDROID_PYTHON_PATH)
        .stdout(Stdio::piped())
        .spawn();
    let mut helper = match helper {
        Ok(h) => h,
        Err(e) => {
            log_error(&format!("cannot start the session services: {e}"));
            if let Some(mut w) = weston {
                stop_weston(&mut w);
            }
            std::process::exit(1);
        }
    };
    let on_unlock = opts.on_unlock.clone();
    if let Some(out) = helper.stdout.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let line = line.unwrap_or_default();
                if line == "UNLOCKED" {
                    if !on_unlock.is_empty() {
                        let _ = Command::new(&on_unlock[0]).args(&on_unlock[1..]).status();
                    }
                } else if !line.is_empty() {
                    println!("{line}");
                }
            }
        });
    }

    // Signals: SIGHUP/SIGINT/SIGTERM stop the session, SIGUSR1 only stops
    // the services (same as tools.actions.session_manager).
    let term = Arc::new(AtomicBool::new(false));
    let usr1 = Arc::new(AtomicBool::new(false));
    if let Ok(mut signals) = signal_hook::iterator::Signals::new([
        signal_hook::consts::SIGHUP,
        signal_hook::consts::SIGINT,
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGUSR1,
    ]) {
        let term = term.clone();
        let usr1 = usr1.clone();
        std::thread::spawn(move || {
            for sig in signals.forever() {
                if sig == signal_hook::consts::SIGUSR1 {
                    usr1.store(true, Ordering::SeqCst);
                } else {
                    term.store(true, Ordering::SeqCst);
                }
            }
        });
    }

    let mut quit_session = true;
    loop {
        if stop.load(Ordering::SeqCst) || term.load(Ordering::SeqCst) || conn.is_closed() {
            break;
        }
        if usr1.load(Ordering::SeqCst) {
            quit_session = false;
            break;
        }
        // The nested Weston window was closed (or weston died): the session
        // has no display any more. End it so the next start is clean.
        if let Some(w) = weston.as_mut() {
            if matches!(w.try_wait(), Ok(Some(_))) {
                log_error("nested Weston exited, stopping the session");
                weston = None;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    // do_stop: stop the services, stop the nested Weston.
    stop_child(&mut helper);
    if let Some(mut w) = weston {
        stop_weston(&mut w);
    }
    if quit_session {
        stop_container(false);
    }
}
