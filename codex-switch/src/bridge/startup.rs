//! Separate finite CLI commands from the persistent JSONL transport.
use super::{resolved_cli, Store};
use crate::win;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn takes_value(argument: &str) -> bool {
    matches!(
        argument,
        "-c" | "--config"
            | "-p"
            | "--profile"
            | "-C"
            | "--cd"
            | "--enable"
            | "--disable"
            | "-m"
            | "--model"
            | "-s"
            | "--sandbox"
            | "-a"
            | "--ask-for-approval"
            | "--startup-client-info"
    )
}

pub(super) fn is_stdio_server(arguments: &[String]) -> bool {
    let mut args = arguments.iter().map(String::as_str);
    loop {
        match args.next() {
            Some(value) if takes_value(value) => {
                if args.next().is_none() {
                    return false;
                }
            }
            Some("--help" | "-h" | "--version" | "-V") | None => return false,
            Some("app-server") => break,
            Some(value) if value.starts_with('-') => (),
            Some(_) => return false,
        }
    }
    let mut listen = "stdio://";
    while let Some(value) = args.next() {
        match value {
            "--print-startup-config" | "--help" | "-h" | "--version" | "-V" => return false,
            "--listen" => match args.next() {
                Some(value) => listen = value,
                None => return false,
            },
            value if value.starts_with("--listen=") => listen = &value[9..],
            value if takes_value(value) => {
                if args.next().is_none() {
                    return false;
                }
            }
            value if value.starts_with('-') => (),
            // daemon/proxy/schema generators and unknown future subcommands
            // own their lifecycle and must retain their original byte stream.
            _ => return false,
        }
    }
    listen == "stdio://"
}

/// Validate policy startup before closing a working Desktop. This child has the
/// intended home, no stdin, bounded output/time, and never signs the user out.
pub(crate) fn preflight(store: &Store, desktop_version: Option<&str>) -> Result<()> {
    let executable = resolved_cli(store)?;
    let mut child = Command::new(&executable)
        .args(["app-server", "--print-startup-config", "--startup-client-info"])
        .arg(json!({"name":"codex_desktop", "title":"Codex Desktop", "version":desktop_version.unwrap_or("0.0.0")}).to_string())
        .env("CODEX_HOME", &store.codex_home)
        .env("CODEX_CLI_PATH", &executable)
        .creation_flags(win::CREATE_NO_WINDOW)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().context("无法执行后台启动配置检查；已保留当前 Codex")?;
    let stdout = child.stdout.take().context("启动检查输出管道不可用")?;
    let (tx, rx) = mpsc::channel();
    const MAX_OUTPUT: u64 = 1024 * 1024;
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout
            .take(MAX_OUTPUT + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = tx.send(result);
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                if let Err(error) = result {
                    return Err(error).context("后台启动检查失败；已保留当前 Codex");
                }
                bail!("后台启动配置检查超时；已保留当前 Codex，账号未改动");
            }
        }
    };
    if !status.success() {
        bail!(
            "后台启动配置检查失败（退出码 {}）；已保留当前 Codex，账号未改动",
            status.code().unwrap_or(-1)
        );
    }
    let bytes = rx
        .recv_timeout(Duration::from_secs(1))
        .context("后台启动检查输出未结束；已保留当前 Codex")??;
    if bytes.len() as u64 > MAX_OUTPUT {
        bail!("后台启动检查输出过大；已保留当前 Codex");
    }
    let value: Value = serde_json::from_slice(&bytes)
        .context("后台启动配置响应格式无效；已保留当前 Codex，账号未改动")?;
    if value.get("error").is_some()
        || value
            .get("appServerVersion")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
        || value
            .get("configRequirements")
            .and_then(Value::as_object)
            .is_none_or(|v| !v.contains_key("requirements"))
    {
        bail!("后台未返回有效启动配置；已保留当前 Codex，账号未改动");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classifies_stdio_commands_and_keeps_option_values_out_of_subcommands() {
        for args in [
            vec!["app-server"],
            vec!["app-server", "--stdio"],
            vec!["-c", "proxy", "app-server", "--listen", "stdio://"],
            vec![
                "app-server",
                "--listen=stdio://",
                "--analytics-default-enabled",
            ],
        ] {
            assert!(is_stdio_server(
                &args.into_iter().map(str::to_owned).collect::<Vec<_>>()
            ));
        }
        for args in [
            vec!["app-server", "--print-startup-config"],
            vec!["app-server", "--print-startup-config", "--startup-sign-out"],
            vec!["app-server", "--help"],
            vec!["app-server", "--version"],
            vec!["app-server", "--listen", "ws://127.0.0.1:0"],
            vec!["app-server", "--listen=ws://127.0.0.1:0"],
            vec!["app-server", "--listen=off"],
            vec!["app-server", "--listen"],
            vec!["app-server", "daemon", "start"],
            vec!["app-server", "proxy"],
            vec!["app-server", "generate-ts"],
            vec!["app-server", "generate-json-schema"],
            vec!["-c", "app-server", "--version"],
            vec!["exec", "app-server"],
        ] {
            assert!(!is_stdio_server(
                &args.into_iter().map(str::to_owned).collect::<Vec<_>>()
            ));
        }
    }
}
