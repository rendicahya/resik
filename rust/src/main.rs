//! Resik - safe cleanup for Windows and developer-tool caches.
//!
//! Run "resik --help" for usage.

// Some shared pieces (TargetMeta::category, Status::Unknown, and others) are
// used only by the picker and the JSON report, which are not ported yet;
// remove this once they are.
#![allow(dead_code)]

mod analysis;
mod args;
mod catalog;
mod cleanup;
mod cli;
mod console;
mod deletion;
mod filesystem;
mod json;
mod model;
mod native;
mod picker;
mod process;
mod report;
mod selection;
mod spinner;
mod targets;
mod util;
mod win;
mod xml;

#[cfg(test)]
mod test_support;

use std::panic::{AssertUnwindSafe, catch_unwind};

fn main() {
    // A panic in a target becomes that target's Failed result; the default
    // hook would also print it in the middle of the report.
    std::panic::set_hook(Box::new(|_| {}));

    let arguments: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let mut host = console::ConsoleHost;
    let code = match catch_unwind(AssertUnwindSafe(|| cli::run(&arguments, &catalog::targets(), &mut host))) {
        Ok(code) => code,
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown error".to_string());
            eprintln!("resik: Unexpected error: {message}");
            1
        }
    };
    std::process::exit(code);
}
