use serde::Serialize;
use serde_json::Value;
use std::io::{self, IsTerminal, Write};

pub fn colors_enabled_stdout() -> bool {
    std::env::var_os("NO_COLOR").is_none() && io::stdout().is_terminal()
}

pub fn colors_enabled_stderr() -> bool {
    std::env::var_os("NO_COLOR").is_none() && io::stderr().is_terminal()
}

pub fn is_quiet(flag_quiet: bool) -> bool {
    flag_quiet || std::env::var("CF_QUIET").map(|v| v == "1" || v == "true").unwrap_or(false)
}

pub fn print_json<T: Serialize>(value: &T, quiet: bool) {
    if quiet {
        return;
    }
    match serde_json::to_value(value) {
        Ok(v) => print_json_value(&v, quiet, None),
        Err(e) => print_error(&format!("Failed to serialize output: {e}")),
    }
}

pub fn print_json_value(value: &Value, quiet: bool, success_label: Option<&str>) {
    if quiet {
        return;
    }
    let unwrapped = unwrap_list_envelope(value);
    if unwrapped.is_null() {
        if let Some(label) = success_label {
            print_success(label, quiet);
        }
        return;
    }
    let pretty = serde_json::to_string_pretty(unwrapped).unwrap_or_else(|_| unwrapped.to_string());
    let mut out = io::stdout().lock();
    if colors_enabled_stdout() && pretty.len() <= 50_000 {
        let _ = writeln!(out, "{}", colorize_json(&pretty));
    } else {
        let _ = writeln!(out, "{pretty}");
    }
}

/// Match official cf CLI behavior: if an object has `result` (array) and `result_info`,
/// output the `result` array directly on stdout.
fn unwrap_list_envelope(value: &Value) -> &Value {
    if let Some(obj) = value.as_object() {
        if let (Some(res), true) = (obj.get("result"), obj.contains_key("result_info")) {
            if res.is_array() {
                return res;
            }
        }
    }
    value
}

pub fn print_success(msg: &str, quiet: bool) {
    if is_quiet(quiet) {
        return;
    }
    if io::stderr().is_terminal() {
        if colors_enabled_stderr() {
            eprintln!("\x1b[32m✓\x1b[0m {msg}");
        } else {
            eprintln!("✓ {msg}");
        }
    }
}

pub fn print_info(msg: &str, quiet: bool) {
    if is_quiet(quiet) {
        return;
    }
    if colors_enabled_stderr() {
        eprintln!("\x1b[36mℹ\x1b[0m {msg}");
    } else {
        eprintln!("ℹ {msg}");
    }
}

pub fn print_warn(msg: &str) {
    if colors_enabled_stderr() {
        eprintln!("\x1b[33m▲\x1b[0m {msg}");
    } else {
        eprintln!("▲ {msg}");
    }
}

pub fn print_error(msg: &str) {
    if colors_enabled_stderr() {
        eprintln!("\x1b[31m✘\x1b[0m {msg}");
    } else {
        eprintln!("✘ {msg}");
    }
}

fn colorize_json(pretty: &str) -> String {
    let mut out = String::with_capacity(pretty.len() + pretty.len() / 4);
    for line in pretty.lines() {
        let trimmed = line.trim_start();
        let indent = &line[..line.len() - trimmed.len()];
        out.push_str(indent);
        if let Some(colon_idx) = find_key_colon(trimmed) {
            let key = &trimmed[..colon_idx];
            let rest = &trimmed[colon_idx + 1..];
            out.push_str("\x1b[36m");
            out.push_str(key);
            out.push_str("\x1b[0m:");
            colorize_value(rest, &mut out);
        } else {
            colorize_value(trimmed, &mut out);
        }
        out.push('\n');
    }
    if out.ends_with('\n') {
        out.pop();
    }
    out
}

fn find_key_colon(s: &str) -> Option<usize> {
    if !s.starts_with('"') {
        return None;
    }
    let bytes = s.as_bytes();
    let mut i = 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'"' {
            if i + 1 < bytes.len() && bytes[i + 1] == b':' {
                return Some(i + 1);
            }
            return None;
        }
        i += 1;
    }
    None
}

fn colorize_value(s: &str, out: &mut String) {
    let leading_ws = s.len() - s.trim_start().len();
    out.push_str(&s[..leading_ws]);
    let trimmed = &s[leading_ws..];
    let (core, comma) = match trimmed.strip_suffix(',') {
        Some(c) => (c, ","),
        None => (trimmed, ""),
    };
    if core.starts_with('"') && core.ends_with('"') && core.len() >= 2 {
        out.push_str("\x1b[32m");
        out.push_str(core);
        out.push_str("\x1b[0m");
    } else if core == "true" || core == "false" {
        out.push_str("\x1b[35m");
        out.push_str(core);
        out.push_str("\x1b[0m");
    } else if core == "null" {
        out.push_str("\x1b[90m");
        out.push_str(core);
        out.push_str("\x1b[0m");
    } else if !core.is_empty()
        && core
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'.' | b'e' | b'E' | b'+'))
    {
        out.push_str("\x1b[33m");
        out.push_str(core);
        out.push_str("\x1b[0m");
    } else {
        out.push_str(core);
    }
    out.push_str(comma);
}
