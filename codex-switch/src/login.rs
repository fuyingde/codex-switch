//! 浏览器登录新账号：借 `codex app-server` 自己的 OAuth 流程，把凭证写进隔离目录，
//! 再导入成账号。全程不碰当前活动的 Codex 登录。

use crate::codex;
use crate::rpc::AppServer;
use crate::store::{Account, Store};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BrowserMode {
    Default,
    Private,
}

pub fn login_new_account(cancel: &AtomicBool, mode: BrowserMode) -> Result<Account> {
    let store = Store::discover()?;
    let executable = codex::locate().context("没有找到 codex.exe，无法使用浏览器登录")?;

    // 隔离目录：登录期间 codex 只写这里，原来的账号完全不受影响。
    let home = store.root.join(format!("login-{}", std::process::id()));
    if home.exists() {
        let _ = std::fs::remove_dir_all(&home);
    }
    std::fs::create_dir_all(&home)
        .with_context(|| format!("创建临时登录目录失败：{}", home.display()))?;

    let outcome = (|| -> Result<Account> {
        let mut server = AppServer::start(&executable, &home)?;
        server.initialize()?;

        let start = server.request(
            "account/login/start",
            serde_json::json!({
                "type": "chatgpt",
                "useHostedLoginSuccessPage": true,
                "appBrand": "codex"
            }),
        )?;
        let auth_url = start
            .get("authUrl")
            .and_then(Value::as_str)
            .context("登录接口没有返回 authUrl")?;
        open_login_url(auth_url, mode)?;

        let completion = server.wait_notification_cancellable(
            "account/login/completed",
            Duration::from_secs(600),
            Some(cancel),
        )?;
        let params = completion.get("params").cloned().unwrap_or(Value::Null);
        let success = params
            .get("success")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !success {
            let message = params
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("浏览器登录未完成");
            bail!("浏览器登录失败：{message}");
        }

        let credential = home.join("auth.json");
        if !credential.exists() {
            bail!("登录完成但没有生成 auth.json");
        }
        store.import(&credential)
    })();

    let _ = std::fs::remove_dir_all(&home);
    outcome
}

fn open_login_url(url: &str, mode: BrowserMode) -> Result<()> {
    match mode {
        BrowserMode::Default => open_url(url),
        BrowserMode::Private => open_private_url(url),
    }
}

pub(crate) fn open_url(url: &str) -> Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let operation = to_wide("open");
    let target = to_wide(url);
    unsafe {
        let result = ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        );
        if (result as isize) <= 32 {
            bail!("无法打开浏览器（ShellExecute 返回 {}）", result as isize);
        }
    }
    Ok(())
}

/// Open the user's default browser executable directly so its private-window
/// flag is applied. ShellExecute alone cannot express that flag safely.
fn open_private_url(url: &str) -> Result<()> {
    let executable = default_browser_executable().or_else(|_| {
        let command = default_browser_command()?;
        executable_from_command(&command).context("默认浏览器启动命令格式无效")
    })?;
    let private_flag = private_flag(&executable).with_context(|| {
        format!(
            "默认浏览器 {} 不支持自动打开无痕窗口；请将默认浏览器改为 Edge、Chrome、Firefox、Brave、Opera、Vivaldi 或 Chromium 后重试",
            executable.display()
        )
    })?;
    Command::new(&executable)
        .arg(private_flag)
        .arg(url)
        .spawn()
        .with_context(|| format!("无法启动无痕浏览器：{}", executable.display()))?;
    Ok(())
}

/// Windows resolves protocol associations even when the UserChoice registry
/// value is stored elsewhere or unavailable to this process.
fn default_browser_executable() -> Result<PathBuf> {
    use windows_sys::Win32::UI::Shell::{
        AssocQueryStringW, ASSOCF_IS_PROTOCOL, ASSOCSTR_EXECUTABLE,
    };
    let protocol = to_wide("https");
    unsafe {
        let mut length = 0u32;
        AssocQueryStringW(
            ASSOCF_IS_PROTOCOL,
            ASSOCSTR_EXECUTABLE,
            protocol.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            &mut length,
        );
        if length < 2 {
            bail!("无法读取默认浏览器");
        }
        let mut buffer = vec![0u16; length as usize];
        let status = AssocQueryStringW(
            ASSOCF_IS_PROTOCOL,
            ASSOCSTR_EXECUTABLE,
            protocol.as_ptr(),
            std::ptr::null(),
            buffer.as_mut_ptr(),
            &mut length,
        );
        if status != 0 {
            bail!("无法读取默认浏览器（{status}）");
        }
        let executable = PathBuf::from(String::from_utf16_lossy(&buffer).trim_end_matches('\0'));
        if !executable.is_file() {
            bail!("默认浏览器程序不存在：{}", executable.display());
        }
        Ok(executable)
    }
}

fn default_browser_command() -> Result<String> {
    let user_choice = registry_string(
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
        Some("ProgId"),
    )
    .context("无法读取默认浏览器")?;
    registry_string(
        &format!(r"Software\Classes\{user_choice}\shell\open\command"),
        None,
    )
    .or_else(|_| registry_string(&format!(r"{user_choice}\shell\open\command"), None))
    .context("无法读取默认浏览器启动命令")
}

fn registry_string(key: &str, value: Option<&str>) -> Result<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let key = to_wide(key);
    let value = value.map(to_wide);
    unsafe {
        let mut bytes = 0u32;
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut bytes,
        );
        if status != 0 || bytes < 2 || bytes % 2 != 0 {
            bail!("注册表读取失败（{status}）");
        }
        let mut buffer = vec![0u16; (bytes as usize).div_ceil(2)];
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        );
        if status != 0 {
            bail!("注册表读取失败（{status}）");
        }
        Ok(String::from_utf16_lossy(&buffer)
            .trim_end_matches('\0')
            .to_owned())
    }
}

fn executable_from_command(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        return rest.find('"').map(|end| PathBuf::from(&rest[..end]));
    }
    command.split_whitespace().next().map(PathBuf::from)
}

fn private_flag(executable: &std::path::Path) -> Option<&'static str> {
    let name = executable
        .file_name()?
        .to_string_lossy()
        .to_ascii_lowercase();
    if name == "msedge.exe" {
        Some("--inprivate")
    } else if name == "firefox.exe" {
        Some("-private-window")
    } else if [
        "chrome.exe",
        "chromium.exe",
        "brave.exe",
        "vivaldi.exe",
        "opera.exe",
    ]
    .iter()
    .any(|browser| name == *browser)
    {
        Some("--incognito")
    } else {
        None
    }
}

fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_browser_flags_match_supported_browsers() {
        assert_eq!(
            private_flag(std::path::Path::new("msedge.exe")),
            Some("--inprivate")
        );
        assert_eq!(
            private_flag(std::path::Path::new("firefox.exe")),
            Some("-private-window")
        );
        assert_eq!(
            private_flag(std::path::Path::new("chrome.exe")),
            Some("--incognito")
        );
        assert_eq!(private_flag(std::path::Path::new("browser.exe")), None);
    }

    #[test]
    fn extracts_quoted_default_browser_path() {
        assert_eq!(
            executable_from_command(
                r#""C:\Program Files\Google\Chrome\Application\chrome.exe" --single-argument "%1""#
            ),
            Some(PathBuf::from(
                r"C:\Program Files\Google\Chrome\Application\chrome.exe"
            ))
        );
    }
}
