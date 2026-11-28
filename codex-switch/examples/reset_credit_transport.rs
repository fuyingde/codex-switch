//! Test harness for the actual reset-credit RPC with fake app-server processes only.
#![allow(dead_code)]
#[path = "../src/codex.rs"]
mod codex;
#[path = "../src/rpc.rs"]
mod rpc;
#[path = "../src/usage.rs"]
mod usage;
mod win {
    pub const CREATE_NO_WINDOW: u32 = 0x08000000;
}

use std::path::PathBuf;

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let executable = PathBuf::from(&args[0]);
    for (index, home) in args[1..].iter().enumerate() {
        let key = usage::new_reset_idempotency_key();
        let result = usage::consume_reset_credit(&executable, &PathBuf::from(home), &key)
            .map(|outcome| format!("{outcome:?}"))
            .map_err(|error| format!("{error:#}"));
        println!("{}", serde_json::json!({"id":index,"result":result}));
    }
}
