//! 找到 `codex.exe`（app-server 和额度查询都依赖它）。

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

const DESKTOP_COMPONENTS: [&str; 4] = [
    "codex.exe",
    "codex-code-mode-host.exe",
    "codex-command-runner.exe",
    "codex-windows-sandbox-setup.exe",
];

fn desktop_bin() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("OpenAI/Codex/bin"))
}

fn normalized(path: &Path) -> String {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    absolute
        .canonicalize()
        .unwrap_or(absolute)
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .to_lowercase()
}

/// Classify by location, including deleted cached paths, never by directory name.
fn is_desktop_runtime(path: &Path) -> bool {
    desktop_bin().is_some_and(|bin| {
        path.parent()
            .and_then(Path::parent)
            .is_some_and(|parent| normalized(parent) == normalized(&bin))
    })
}

fn validate_desktop(path: &Path) -> Result<()> {
    let directory = path.parent().context("运行目录无效")?;
    let missing: Vec<_> = DESKTOP_COMPONENTS
        .into_iter()
        .filter(|name| !directory.join(name).is_file())
        .collect();
    if !missing.is_empty() {
        bail!(
            "Codex 桌面运行目录不完整：{}；缺少 {}",
            directory.display(),
            missing.join("、")
        );
    }
    Ok(())
}

/// Recheck immediately before spawning; standalone CLIs and fixtures need only
/// their executable, while Desktop-managed runtimes require all helpers.
pub fn validate_executable(path: &Path) -> Result<()> {
    if is_bridge(path) {
        bail!("原版 CLI 不能指向无感桥接器自身");
    }
    if is_desktop_runtime(path) {
        validate_desktop(path)?;
    }
    if !path.is_file() {
        bail!("Codex 程序不存在：{}", path.display());
    }
    Ok(())
}

pub fn resolve_runtime(explicit: Option<&Path>, cached: Option<&Path>) -> Result<PathBuf> {
    if let Some(path) = explicit {
        match validate_executable(path) {
            Ok(()) => return Ok(path.to_path_buf()),
            Err(error) if !is_desktop_runtime(path) => return Err(error),
            // Desktop installation paths become stale after updates. Rediscover
            // instead of permanently trusting either an override or the cache.
            Err(_) => {}
        }
    }
    let discovered = from_local_app_data();
    if let Ok(path) = &discovered {
        return Ok(path.clone());
    }
    if let Some(path) = from_path() {
        return Ok(path);
    }
    if let Some(path) = cached {
        if validate_executable(path).is_ok() {
            return Ok(path.to_path_buf());
        }
    }
    let reason = discovered.unwrap_err();
    bail!("找不到可用的原版 Codex：{reason:#}；PATH 和保存路径也无有效程序。已保留当前客户端，账号凭据未改动")
}

pub fn locate() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("CODEX_CLI_PATH") {
        let path = PathBuf::from(explicit);
        if !is_bridge(&path) {
            return resolve_runtime(Some(&path), None).ok();
        }
    }
    desktop_cli()
}

/// Match the Desktop runtime before considering an independently installed CLI on PATH.
pub fn desktop_cli() -> Option<PathBuf> {
    resolve_runtime(None, None).ok()
}

fn from_path() -> Option<PathBuf> {
    let value = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&value) {
        for name in ["codex.exe", "codex"] {
            let candidate = directory.join(name);
            if validate_executable(&candidate).is_ok() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn is_bridge(path: &std::path::Path) -> bool {
    path.file_stem().is_some_and(|name| {
        name.to_string_lossy()
            .eq_ignore_ascii_case("codex-switch-bridge")
    })
}

/// Directory names are opaque. Only rank complete runtimes by EXE mtime.
fn from_local_app_data() -> Result<PathBuf> {
    let bin = desktop_bin().context("缺少 LOCALAPPDATA，无法查找桌面运行目录")?;
    let entries = std::fs::read_dir(&bin)
        .with_context(|| format!("无法读取桌面运行目录 {}", bin.display()))?;
    let mut rejected = Vec::new();
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path().join("codex.exe"))
        .filter(|path| match validate_desktop(path) {
            Ok(()) => true,
            Err(error) => {
                rejected.push(error.to_string());
                false
            }
        })
        .filter_map(|path| {
            let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
            Some((modified, path))
        })
        .collect();
    candidates.sort_by(|left, right| right.0.cmp(&left.0));
    candidates
        .into_iter()
        .next()
        .map(|(_, path)| path)
        .with_context(|| {
            format!(
                "没有组件完整的 Codex 桌面运行目录：{}",
                if rejected.is_empty() {
                    bin.display().to_string()
                } else {
                    rejected.join("；")
                }
            )
        })
}

pub fn describe_search() -> String {
    let path_state = match from_path() {
        Some(path) => format!("PATH 里找到了 {}", path.display()),
        None => "PATH 里没有 codex.exe".to_string(),
    };
    let local_state = match from_local_app_data() {
        Ok(path) => format!("LOCALAPPDATA 里找到了 {}", path.display()),
        Err(error) => format!("{error:#}"),
    };
    format!("{path_state}；{local_state}")
}
