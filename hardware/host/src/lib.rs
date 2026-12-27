//! Candidate admission and resident services. Installed roles remain disabled.
#![deny(unsafe_code)]
#[cfg(test)]
use openme_core_domain::SimHost;
use openme_ipc::Result;
use openme_protocol::{wire::*, *};
use std::time::Instant;
use windows::Win32::Foundation::HANDLE;
mod audit;
mod diagnostics;
#[allow(unsafe_code)]
#[path = "../../../crates/openme-core-isolated/src/auxiliary/mod.rs"]
pub mod auxiliary;
#[allow(unsafe_code)]
#[path = "../../../crates/openme-core-isolated/src/child.rs"]
mod child;
pub mod cli;
pub mod drain;
#[allow(unsafe_code)]
#[path = "../../../crates/openme-core-isolated/src/osd.rs"]
pub mod osd;
pub mod pairing;
#[allow(unsafe_code)]
pub mod platform;
pub mod runtime;
#[allow(unsafe_code)]
#[path = "../../../crates/openme-core-isolated/src/tray.rs"]
pub mod tray;
