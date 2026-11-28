//! Offline reset-credit app-server fixture; no credentials or network.
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::PathBuf;

fn emit(value: Value) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{value}").unwrap();
    out.flush().unwrap();
}

fn main() {
    let home = PathBuf::from(std::env::var_os("CODEX_HOME").unwrap());
    let config: Value =
        serde_json::from_slice(&std::fs::read(home.join("fixture.json")).unwrap()).unwrap();
    let scenario = config["scenario"].as_str().unwrap_or("reset");
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(home.join(format!("reset-transport-{}.jsonl", std::process::id())))
        .unwrap();
    for line in std::io::stdin().lock().lines() {
        let value: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let method = value["method"].as_str().unwrap_or("");
        if method == "initialized" {
            continue;
        }
        writeln!(log, "{}", json!({"method":method,"params":value["params"]})).unwrap();
        log.flush().unwrap();
        let result = match method {
            "initialize" => Ok(json!({"userAgent":"synthetic-reset"})),
            "account/rateLimitResetCredit/consume" => match scenario {
                "reset" => Ok(json!({"outcome":"reset"})),
                "already" => Ok(json!({"outcome":"alreadyRedeemed"})),
                "nothing" => Ok(json!({"outcome":"nothingToReset"})),
                "no-credit" => Ok(json!({"outcome":"noCredit"})),
                "unknown" => Ok(json!({"outcome":"futureOutcome"})),
                "rejected" => Err("synthetic server rejected redemption"),
                _ => Err("unexpected fixture scenario"),
            },
            _ => Err("unexpected method"),
        };
        match result {
            Ok(result) => emit(json!({"id":value["id"],"result":result})),
            Err(message) => {
                emit(json!({"id":value["id"],"error":{"code":-32603,"message":message}}))
            }
        }
    }
}
