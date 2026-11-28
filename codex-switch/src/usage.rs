//! 读取某个 profile 的额度：启动该 profile 的 app-server，调用 `account/rateLimits/read`。
//!
//! 展示全部 `rateLimitsByLimitId` 配额桶及其周期窗口，并兼容旧版单桶响应。
//! 历史 5 小时/每周字段只为旧调用方保留；界面使用动态的配额项列表。

use crate::rpc::AppServer;
use anyhow::{bail, Result};
use serde_json::Value;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Default)]
pub struct Usage {
    /// Current account plan reported by the authenticated app-server snapshot.
    pub plan: Option<String>,
    pub windows: Vec<QuotaWindow>,
    pub five_hour_remaining: Option<u8>,
    pub five_hour_resets_at: Option<i64>,
    pub weekly_remaining: Option<u8>,
    pub weekly_resets_at: Option<i64>,
    pub reset_credits: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetCreditOutcome {
    Reset,
    AlreadyRedeemed,
    NothingToReset,
    NoCredit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotaWindow {
    pub limit: String,
    pub duration_minutes: Option<i64>,
    /// `None` 表示服务端只提供余额，没有提供可用百分比。
    pub remaining: Option<u8>,
    pub resets_at: Option<i64>,
    /// 非时间窗口的服务端类型，例如「用量上限」或「余额」。
    pub period_label: Option<String>,
    /// 服务端提供的原始余额；不对金额做本地换算。
    pub detail: Option<String>,
}

// Stagger child initialization, not quota requests. Simultaneously cold-starting
// many full runtimes needlessly competes for disk/CPU and startup network work.
static STARTUP: Mutex<()> = Mutex::new(());
static RESET_REQUEST_ID: AtomicU64 = AtomicU64::new(1);

pub fn read(codex: &Path, profile_home: &Path) -> Result<Usage> {
    let mut server = start_reader(codex, profile_home)?;
    let params = serde_json::json!({"excludeResetCreditDetails": true});
    let result = match server.request("account/rateLimits/read", params.clone()) {
        Ok(result) => result,
        Err(error) if unsupported_params(&error.to_string()) => {
            // Older runtimes may strictly reject the newer optional parameter.
            server.request("account/rateLimits/read", serde_json::json!({}))?
        }
        Err(error) if transient_network_error(&error.to_string()) => {
            // Retry one failed read, reusing the initialized child and its HTTP client.
            // Never restart Desktop, refresh another profile, or retry an auth rejection.
            std::thread::sleep(Duration::from_millis(250));
            server.request("account/rateLimits/read", params)?
        }
        Err(error) => return Err(error),
    };
    parse(&result)
}

/// Redeem one available reset credit through the selected profile's app-server.
/// This is a one-shot mutation: failures and timeouts are returned without retry.
pub fn consume_reset_credit(
    codex: &Path,
    profile_home: &Path,
    idempotency_key: &str,
) -> Result<ResetCreditOutcome> {
    let mut server = start_reader(codex, profile_home)?;
    let result = server.request(
        "account/rateLimitResetCredit/consume",
        serde_json::json!({"idempotencyKey": idempotency_key}),
    )?;
    match result.get("outcome").and_then(Value::as_str) {
        Some("reset") => Ok(ResetCreditOutcome::Reset),
        Some("alreadyRedeemed") | Some("already_redeemed") => {
            Ok(ResetCreditOutcome::AlreadyRedeemed)
        }
        Some("nothingToReset") | Some("nothing_to_reset") => Ok(ResetCreditOutcome::NothingToReset),
        Some("noCredit") | Some("no_credit") => Ok(ResetCreditOutcome::NoCredit),
        Some(other) => anyhow::bail!("重置卡请求返回未知结果：{other}"),
        None => anyhow::bail!("重置卡请求没有返回结果"),
    }
}

pub fn new_reset_idempotency_key() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let counter = RESET_REQUEST_ID.fetch_add(1, Ordering::Relaxed) as u128;
    let id = nanos ^ ((std::process::id() as u128) << 64) ^ counter;
    let version = ((id >> 64) as u16 & 0x0fff) | 0x4000;
    let variant = ((id >> 48) as u16 & 0x3fff) | 0x8000;
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        (id >> 96) as u32,
        (id >> 80) as u16,
        version,
        variant,
        id as u64 & 0x0000_ffff_ffff_ffff
    )
}

fn query_overrides(home: &Path) -> Vec<String> {
    let mut overrides = vec![
        "features.plugins=false".into(),
        "features.remote_plugin=false".into(),
    ];
    // ModelsResponse ignores the cache metadata and reads its `models` array.
    // A quota-only child does not need to download a model catalog on every click.
    let cache = home.join("models_cache.json");
    let usable = std::fs::metadata(&cache)
        .ok()
        .filter(|m| m.len() <= 8 * 1024 * 1024)
        .and_then(|_| std::fs::read(&cache).ok())
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| {
            value.get("models").and_then(Value::as_array).map(|models| {
                !models.is_empty()
                    && models
                        .iter()
                        .all(|m| m.get("slug").and_then(Value::as_str).is_some())
            })
        })
        .unwrap_or(false);
    if usable && cache.is_absolute() {
        // JSON quoted strings are also valid TOML basic strings, including backslashes.
        overrides.push(format!(
            "model_catalog_json={}",
            serde_json::to_string(&cache.to_string_lossy()).unwrap()
        ));
    }
    overrides
}

fn start_reader(codex: &Path, home: &Path) -> Result<AppServer> {
    let mut overrides = query_overrides(home);
    let mut server = spawn_reader(codex, home, &overrides)?;
    if let Err(error) = server.initialize() {
        let text = error.to_string().to_lowercase();
        if overrides
            .iter()
            .any(|s| s.starts_with("model_catalog_json="))
            && [
                "model_catalog",
                "failed to parse",
                "missing field",
                "unknown field",
                "unknown variant",
                "app-server 提前退出",
                "写入 app-server 失败",
                "刷新 app-server stdin 失败",
            ]
            .iter()
            .any(|needle| text.contains(needle))
        {
            // A stale catalog schema must not make a saved account unusable.
            drop(server);
            overrides.retain(|s| !s.starts_with("model_catalog_json="));
            server = spawn_reader(codex, home, &overrides)?;
            server.initialize()?;
        } else {
            return Err(error);
        }
    }
    Ok(server)
}

fn spawn_reader(codex: &Path, home: &Path, overrides: &[String]) -> Result<AppServer> {
    let _startup = STARTUP
        .lock()
        .map_err(|_| anyhow::anyhow!("刷新服务初始化失败"))?;
    let server = AppServer::start_with_overrides(codex, home, overrides)?;
    // A small launch gap avoids a cold-start burst. Release before initialize()
    // so one stalled profile cannot hold every other account behind a global lock.
    std::thread::sleep(Duration::from_millis(50));
    Ok(server)
}

fn unsupported_params(text: &str) -> bool {
    let text = text.to_lowercase();
    text.contains("unknown field")
        || text.contains("invalid params")
        || text.contains("invalid parameters")
}

fn transient_network_error(text: &str) -> bool {
    let text = text.to_lowercase();
    // RPC timeouts have no result and may still be running: do not pile another
    // request onto that child. Permanent authentication errors also fail immediately.
    if [
        "401",
        "403",
        "unauthorized",
        "invalid_grant",
        "refresh token",
        "authentication",
    ]
    .iter()
    .any(|needle| text.contains(needle))
    {
        return false;
    }
    [
        "error sending request",
        "connection reset",
        "connection closed",
        "connection refused",
        "temporarily unavailable",
        "502 bad gateway",
        "503 service unavailable",
        "504 gateway timeout",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn parse(result: &Value) -> Result<Usage> {
    let bucket = result
        .get("rateLimitsByLimitId")
        .and_then(|value| value.get("codex"))
        .or_else(|| result.get("rateLimits"));
    let plan = bucket
        .and_then(|bucket| bucket.get("planType"))
        .or_else(|| {
            result
                .get("rateLimitsByLimitId")
                .and_then(Value::as_object)
                .and_then(|snapshots| snapshots.values().find_map(|v| v.get("planType")))
        })
        .or_else(|| result.pointer("/rateLimits/planType"))
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);

    // Free accounts and accounts without a currently exposed Codex allowance can
    // legitimately return an empty `rateLimitsByLimitId` object.  The RPC and
    // authentication have still succeeded; represent that as "no quota data"
    // so the UI uses its neutral empty state instead of falsely reporting a
    // read failure.  A response with neither rate-limit field is still an
    // invalid response and remains an error.
    let mut quota_windows = Vec::new();
    let snapshots = result
        .get("rateLimitsByLimitId")
        .and_then(Value::as_object)
        .filter(|buckets| !buckets.is_empty());
    if let Some(snapshots) = snapshots {
        for (id, snapshot) in snapshots {
            collect_windows(&mut quota_windows, id, snapshot);
        }
    } else if let Some(snapshot) = result.get("rateLimits") {
        let id = snapshot
            .get("limitId")
            .and_then(Value::as_str)
            .unwrap_or("codex");
        collect_windows(&mut quota_windows, id, snapshot);
    }
    quota_windows.sort_by(|a, b| {
        a.limit
            .cmp(&b.limit)
            .then(a.duration_minutes.cmp(&b.duration_minutes))
    });

    let Some(bucket) = bucket else {
        if result.get("rateLimitsByLimitId").is_some() || result.get("rateLimits").is_some() {
            return Ok(Usage {
                plan,
                windows: quota_windows,
                ..Usage::default()
            });
        }
        bail!("响应里没有速率限制数据（账号可能未登录或额度不可用）");
    };

    let snapshot_windows: Vec<Window> = ["primary", "secondary"]
        .iter()
        .filter_map(|key| bucket.get(*key).and_then(parse_window))
        .collect();

    let weekly = snapshot_windows
        .iter()
        .filter(|window| {
            window
                .minutes
                .is_some_and(|m| (6 * 24 * 60..=8 * 24 * 60).contains(&m))
        })
        .max_by_key(|window| window.minutes);

    let five_hour = snapshot_windows
        .iter()
        .find(|window| window.minutes == Some(5 * 60));
    let reset_credits = result
        .get("rateLimitResetCredits")
        .and_then(|value| value.get("availableCount"))
        .and_then(Value::as_u64)
        .map(|value| value as u32);

    Ok(Usage {
        plan,
        windows: quota_windows,
        five_hour_remaining: five_hour.map(|window| remaining(window.used_percent)),
        five_hour_resets_at: five_hour.and_then(|window| window.resets_at),
        weekly_remaining: weekly.map(|window| remaining(window.used_percent)),
        weekly_resets_at: weekly.and_then(|window| window.resets_at),
        reset_credits,
    })
}

fn collect_windows(windows: &mut Vec<QuotaWindow>, id: &str, snapshot: &Value) {
    let limit = snapshot
        .get("limitName")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(id)
        .to_owned();
    for key in ["primary", "secondary"] {
        if let Some(value) = snapshot.get(key).and_then(parse_window) {
            windows.push(QuotaWindow {
                limit: limit.clone(),
                duration_minutes: value.minutes,
                remaining: Some(remaining(value.used_percent)),
                resets_at: value.resets_at,
                period_label: None,
                detail: None,
            });
        }
    }

    if let Some(limit_snapshot) = snapshot.get("individualLimit") {
        if let Some(remaining_percent) = limit_snapshot
            .get("remainingPercent")
            .and_then(Value::as_i64)
            .or_else(|| {
                limit_snapshot
                    .get("remainingPercent")
                    .and_then(Value::as_f64)
                    .map(|value| value.round() as i64)
            })
        {
            windows.push(QuotaWindow {
                limit: limit.clone(),
                duration_minutes: None,
                remaining: Some(remaining(100.0 - remaining_percent as f64)),
                resets_at: limit_snapshot
                    .get("resetsAt")
                    .and_then(Value::as_i64)
                    .or_else(|| {
                        limit_snapshot
                            .get("resetsAt")
                            .and_then(Value::as_f64)
                            .map(|value| value as i64)
                    }),
                period_label: Some("用量上限".into()),
                detail: limit_snapshot
                    .get("used")
                    .and_then(Value::as_str)
                    .zip(limit_snapshot.get("limit").and_then(Value::as_str))
                    .map(|(used, cap)| format!("已用 {used} / {cap}")),
            });
        }
    }

    if let Some(credits) = snapshot.get("credits") {
        let has_credits = credits
            .get("hasCredits")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let unlimited = credits
            .get("unlimited")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let balance = credits.get("balance").and_then(Value::as_str);
        if has_credits || unlimited || balance.is_some() {
            windows.push(QuotaWindow {
                limit,
                duration_minutes: None,
                remaining: None,
                resets_at: None,
                period_label: Some("Credits".into()),
                detail: Some(if unlimited {
                    "不限".into()
                } else {
                    balance
                        .map(|value| format!("{value} credits"))
                        .unwrap_or_else(|| "可用".into())
                }),
            });
        }
    }
}

struct Window {
    used_percent: f64,
    minutes: Option<i64>,
    resets_at: Option<i64>,
}

fn parse_window(value: &Value) -> Option<Window> {
    let used_percent = value.get("usedPercent").and_then(Value::as_f64)?;
    let minutes = value
        .get("windowDurationMins")
        .and_then(Value::as_i64)
        .or_else(|| value.get("durationMinutes").and_then(Value::as_i64));
    let resets_at = value.get("resetsAt").and_then(Value::as_i64).or_else(|| {
        value
            .get("resetsAt")
            .and_then(Value::as_f64)
            .map(|x| x as i64)
    });
    Some(Window {
        used_percent,
        minutes,
        resets_at,
    })
}

fn remaining(used_percent: f64) -> u8 {
    (100.0 - used_percent).round().clamp(0.0, 100.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_only_transient_network_failures_not_auth_or_unfinished_rpc() {
        for text in [
            "error sending request: connection reset",
            "503 Service Unavailable",
        ] {
            assert!(transient_network_error(text));
        }
        for text in [
            "401 Unauthorized: error sending request",
            "403 Forbidden",
            "authentication required",
            "refresh token expired",
            "invalid_grant",
            "等待 app-server 响应超时",
            "request timed out",
            "响应里没有速率限制数据",
        ] {
            assert!(!transient_network_error(text), "{text}");
        }
        assert!(unsupported_params(
            "Invalid params: unknown field excludeResetCreditDetails"
        ));
        assert!(!unsupported_params("401 Unauthorized"));
    }

    #[test]
    fn accepts_free_or_partial_quota_responses_without_marking_them_as_failures() {
        let partial = serde_json::json!({
            "rateLimitsByLimitId": {"codex": {
                "primary": {"usedPercent": 12, "windowDurationMins": 300, "resetsAt": 1900000000}
            }}
        });
        let usage = parse(&partial).unwrap();
        assert_eq!(usage.five_hour_remaining, Some(88));
        assert_eq!(usage.weekly_remaining, None);

        let unavailable = serde_json::json!({"rateLimitsByLimitId": {}});
        let usage = parse(&unavailable).unwrap();
        assert_eq!(usage.five_hour_remaining, None);
        assert_eq!(usage.weekly_remaining, None);

        assert!(parse(&serde_json::json!({"userAgent": "synthetic"})).is_err());
    }

    #[test]
    fn query_only_overrides_use_nonempty_model_cache_and_never_write_config_or_auth() {
        let home = std::env::temp_dir().join(format!(
            "codex-usage-options-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&home).unwrap();
        let cache = home.join("models_cache.json");
        let config = home.join("config.toml");
        let auth = home.join("auth.json");
        std::fs::write(&config, "# synthetic sentinel").unwrap();
        std::fs::write(&auth, "synthetic-no-credential").unwrap();
        assert_eq!(query_overrides(&home).len(), 2);
        for bytes in [r#"{"models":[]}"#, r#"{"models":[{}]}"#, "bad json"] {
            std::fs::write(&cache, bytes).unwrap();
            assert_eq!(query_overrides(&home).len(), 2);
        }
        let bytes = r#"{"models":[{"slug":"synthetic"}],"identity":"synthetic"}"#;
        std::fs::write(&cache, bytes).unwrap();
        let options = query_overrides(&home);
        assert_eq!(options.len(), 3);
        let encoded = options[2].strip_prefix("model_catalog_json=").unwrap();
        let decoded: String = serde_json::from_str(encoded).unwrap();
        assert_eq!(Path::new(&decoded), cache);
        assert_eq!(std::fs::read_to_string(&cache).unwrap(), bytes);
        assert_eq!(
            std::fs::read_to_string(&config).unwrap(),
            "# synthetic sentinel"
        );
        assert_eq!(
            std::fs::read_to_string(&auth).unwrap(),
            "synthetic-no-credential"
        );
        for file in [cache, config, auth] {
            std::fs::remove_file(file).unwrap();
        }
        std::fs::remove_dir(home).unwrap();
    }
}
