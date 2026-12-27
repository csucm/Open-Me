#![forbid(unsafe_code)]
#![cfg_attr(not(test), windows_subsystem = "windows")]
#[cfg(not(panic = "unwind"))]
compile_error!("hardware host requires panic=unwind");
use std::process::ExitCode;
const _: () = assert!(openme_protocol::DEVICE_PROTOCOL == 15);
fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match openme_core_hardware::platform::execute(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err((stage, e)) => {
            eprintln!("Open-Me {stage:?}: {e}");
            ExitCode::from(stage as u8)
        }
    }
}
