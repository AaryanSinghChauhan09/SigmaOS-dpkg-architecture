#![forbid(unsafe_code)]
//! dpkg-architecture — Debian architecture variables.

use std::process::ExitCode;

fn main() -> ExitCode {
    let argv0 = std::env::args()
        .next()
        .unwrap_or_else(|| "dpkg-architecture".into());
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rc = sigmaos_dpkg_architecture::run(&args, &argv0);
    ExitCode::from(rc as u8)
}
