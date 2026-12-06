// SPDX-License-Identifier: GPL-2.0-only
mod actuator;
mod boost;
mod charge_log;
mod charger;
mod config;
mod controller;
mod ctl;
mod daemon;
mod estimator;
mod kpm;
mod scene;
mod sensors;
mod status;
mod sys;
mod thermal;

use std::io;
use std::process::ExitCode;

use sys::RealSys;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let sys = RealSys::default();
    if let ["ctl", rest @ ..] = args.as_slice() {
        return ctl::run(&sys, rest);
    }
    let result = match args.as_slice() {
        ["run"] => daemon::run(&sys),
        ["release"] => actuator::release(&sys),
        ["restore"] => ctl::restore(&sys),
        ["thermal", rest @ ..] => ctl::thermal(&sys, rest),
        ["version"] => {
            println!("oucd {VERSION}");
            Ok(())
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "用法：oucd run | ctl 命令 | release | restore | thermal 命令 | version",
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("oucd：{err}");
            if args.as_slice() == ["run"] && err.kind() == io::ErrorKind::WouldBlock {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}
