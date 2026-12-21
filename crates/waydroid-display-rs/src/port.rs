//! The Rust port of `tools/helpers/display.py`.
//!
//! `rust-anything diff` checks this against what the Python original recorded.
//! The functions keep the original's Python semantics (truthiness, `os.path`
//! handling, error messages), so the port can be dropped into the session
//! manager's place.

#![forbid(unsafe_code)]

use serde_json::{Value, json};

const DEFAULT_WAYLAND_DISPLAY: &str = "wayland-0";
const DEFAULT_X11_SOCKET: &str = "waydroid-x11-0";
const X11_BACKEND: &str = "x11-backend.so";
const X11_SHELL: &str = "kiosk-shell.so";
const DEFAULT_WIDTH: i64 = 480;
const DEFAULT_HEIGHT: i64 = 960;
const XDG_ERROR: &str =
    "XDG_RUNTIME_DIR is not set; please don't start a Waydroid session with 'sudo'!";

/// Python truthiness of a value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// The Python type name of a value, for TypeError messages.
fn py_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                "int"
            } else {
                "float"
            }
        }
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

/// `os.path.isabs` for a `str` (posixpath): `TypeError` for anything else.
fn isabs(v: &Value) -> Result<bool, String> {
    match v {
        Value::String(s) => Ok(s.starts_with('/')),
        _ => Err(format!(
            "TypeError: expected str, bytes or os.PathLike object, not {}",
            py_type_name(v)
        )),
    }
}

/// `os.path.join` for two `str`s (posixpath).
fn join(a: &str, b: &str) -> String {
    if b.starts_with('/') {
        return b.to_string();
    }
    if a.is_empty() {
        return b.to_string();
    }
    if a.ends_with('/') {
        return format!("{a}{b}");
    }
    format!("{a}/{b}")
}

/// Python `str()` of a value, as `weston_command` uses it.
fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(py_repr).collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Object(o) => {
            let parts: Vec<String> = o
                .iter()
                .map(|(k, v)| format!("{}: {}", py_repr(&Value::String(k.clone())), py_repr(v)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

/// Python `repr()` of a value.
fn py_repr(v: &Value) -> String {
    match v {
        Value::String(s) => format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'")),
        _ => py_str(v),
    }
}

/// Port of `session_wayland_display` (`tools/helpers/display.py:25`).
///
/// Unset (`"None"` / empty / None) defaults to "wayland-0" with a warning.
pub fn session_wayland_display(wayland_display: Value) -> Result<Value, String> {
    if wayland_display == Value::String("None".to_string()) || !truthy(&wayland_display) {
        return Ok(json!([DEFAULT_WAYLAND_DISPLAY, true]));
    }
    Ok(json!([wayland_display, false]))
}

/// Port of `wayland_socket_path` (`tools/helpers/display.py:36`).
///
/// Absolute display names are used as-is, otherwise the socket lives in
/// XDG_RUNTIME_DIR. Raises `ValueError` with the message the session manager
/// logs before exiting when XDG_RUNTIME_DIR is unusable.
pub fn wayland_socket_path(
    wayland_display: Value,
    xdg_runtime_dir: Value,
) -> Result<Value, String> {
    if isabs(&wayland_display)? {
        return Ok(wayland_display);
    }
    if xdg_runtime_dir == Value::String("None".to_string()) || !truthy(&xdg_runtime_dir) {
        return Err(format!("ValueError: {XDG_ERROR}"));
    }
    let display = match &wayland_display {
        Value::String(s) => s,
        _ => {
            return Err(format!(
                "TypeError: expected str, bytes or os.PathLike object, not {}",
                py_type_name(&wayland_display)
            ));
        }
    };
    let runtime = match &xdg_runtime_dir {
        Value::String(s) => s,
        _ => {
            return Err(format!(
                "TypeError: expected str, bytes or os.PathLike object, not {}",
                py_type_name(&xdg_runtime_dir)
            ));
        }
    };
    Ok(Value::String(join(runtime, display)))
}

/// Port of `weston_command` (`tools/helpers/display.py:50`).
///
/// The argv of the nested Weston compositor (x11 backend).
pub fn weston_command(socket_name: Value, width: Value, height: Value) -> Result<Value, String> {
    let name = match &socket_name {
        Value::String(s) => s.clone(),
        _ => {
            return Err(format!(
                "TypeError: can only concatenate str (not \"{}\") to str",
                py_type_name(&socket_name)
            ));
        }
    };
    Ok(json!([
        "weston",
        format!("--backend={X11_BACKEND}"),
        format!("--shell={X11_SHELL}"),
        format!("--socket={name}"),
        format!("--width={}", py_str(&width)),
        format!("--height={}", py_str(&height)),
        "--no-config",
        "--idle-time=0",
    ]))
}

/// Python `int()` of a value, `None` where Python raises TypeError or ValueError.
fn py_int(v: &Value) -> Option<i128> {
    match v {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i as i128)
            } else if let Some(u) = n.as_u64() {
                Some(u as i128)
            } else {
                let f = n.as_f64()?;
                if f.is_finite() {
                    Some(f.trunc() as i128)
                } else {
                    None
                }
            }
        }
        Value::String(s) => parse_int_str(s),
        _ => None,
    }
}

/// Python `int(str, 10)`: optional whitespace and sign, digits with single
/// underscores between them.
fn parse_int_str(s: &str) -> Option<i128> {
    let t = s.trim();
    let (neg, digits) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    if digits.is_empty() {
        return None;
    }
    let mut value: i128 = 0;
    let mut prev_underscore = true;
    let mut any_digit = false;
    for c in digits.chars() {
        if c == '_' {
            if prev_underscore {
                return None;
            }
            prev_underscore = true;
            continue;
        }
        let d = c.to_digit(10)? as i128;
        value = value.checked_mul(10)?.checked_add(d)?;
        prev_underscore = false;
        any_digit = true;
    }
    if !any_digit || prev_underscore {
        return None;
    }
    Some(if neg { -value } else { value })
}

/// Port of `display_size` (`tools/helpers/display.py:61`).
///
/// `[width, height]` of the nested Weston output from the
/// persist.waydroid.width / persist.waydroid.height values (strings or None);
/// a missing or unusable value falls back to Waydroid's 480x960 display.
pub fn display_size(width: Value, height: Value) -> Result<Value, String> {
    fn one(value: &Value, default: i64) -> i64 {
        match py_int(value) {
            Some(n) if n > 0 => n as i64,
            _ => default,
        }
    }
    Ok(json!([
        one(&width, DEFAULT_WIDTH),
        one(&height, DEFAULT_HEIGHT)
    ]))
}

/// Port of `plan_session_display` (`tools/helpers/display.py:61`).
///
/// Decides how the session gets its Wayland display: the existing socket, a
/// nested Weston on X11, or the same error the session manager prints.
pub fn plan_session_display(
    wayland_display: Value,
    xdg_runtime_dir: Value,
    x11_display: Value,
    socket_exists: Value,
) -> Result<Value, String> {
    let mut warning = false;
    let mut display = wayland_display;
    if display == Value::Null || display == Value::String("None".to_string()) || !truthy(&display) {
        display = Value::String(DEFAULT_WAYLAND_DISPLAY.to_string());
        warning = true;
    }

    let socket_path = match wayland_socket_path(display.clone(), xdg_runtime_dir.clone()) {
        Ok(p) => p,
        Err(e) => {
            if let Some(message) = e.strip_prefix("ValueError: ") {
                return Ok(json!({"action": "error", "message": message}));
            }
            return Err(e);
        }
    };

    if truthy(&socket_exists) {
        return Ok(json!({
            "action": "use",
            "wayland_display": display,
            "socket_path": socket_path,
            "warning": warning,
        }));
    }

    // X11 fallback: run the session on a nested Weston (x11 backend).
    if x11_display != Value::Null
        && x11_display != Value::String("None".to_string())
        && truthy(&x11_display)
    {
        if xdg_runtime_dir == Value::Null
            || xdg_runtime_dir == Value::String("None".to_string())
            || !truthy(&xdg_runtime_dir)
        {
            return Ok(json!({"action": "error", "message": XDG_ERROR}));
        }
        let runtime = match &xdg_runtime_dir {
            Value::String(s) => s,
            _ => {
                return Err(format!(
                    "TypeError: expected str, bytes or os.PathLike object, not {}",
                    py_type_name(&xdg_runtime_dir)
                ));
            }
        };
        let socket_path = join(runtime, DEFAULT_X11_SOCKET);
        return Ok(json!({
            "action": "weston",
            "wayland_display": DEFAULT_X11_SOCKET,
            "socket_path": socket_path,
            "x11_display": x11_display,
            "warning": warning,
        }));
    }

    let socket_path = match &socket_path {
        Value::String(s) => s.clone(),
        other => py_str(other),
    };
    Ok(json!({
        "action": "error",
        "message": format!("Wayland socket '{socket_path}' doesn't exist; are you running a Wayland compositor?"),
    }))
}
