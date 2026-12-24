//! `unbound-engine-hub` 可执行入口。

#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

use std::process::ExitCode;

fn main() -> ExitCode {
    unbound_engine_hub::run_from_env()
}
