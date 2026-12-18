//! Platform services used by the native desktop, CLI and background host.
use std::{path::PathBuf, sync::Arc};
use writan_history as history;

pub mod agent_launch;
pub mod agents;
pub mod analytics;
pub mod cli;
pub mod collab;
pub mod command;
pub mod defaults;
pub mod files;
pub mod headless;
pub mod heic;
pub mod instance;
pub mod launch_services;
pub mod ocr;
pub mod omarchy;
#[cfg(test)]
mod prop_tests;
pub mod remote;
pub mod render_report;
pub mod self_update;
pub mod signature;
pub mod system_ocr;
pub mod tex;
pub mod themes;
pub mod update;

pub const IDENTIFIER: &str = "com.eliroizman.workspace";

type EventSink = dyn Fn(&str, serde_json::Value) + Send + Sync;
/// Events leave the service runtime through a caller-owned sink. No UI
/// handle crosses threads. Dropping the receiver disconnects the producer.
#[derive(Clone)]
pub struct Services {
    events: Arc<EventSink>,
}
impl Services {
    pub fn new(events: impl Fn(&str, serde_json::Value) + Send + Sync + 'static) -> Self {
        Self {
            events: Arc::new(events),
        }
    }
    pub fn emit(&self, name: &str, value: impl serde::Serialize) -> serde_json::Result<()> {
        (self.events)(name, serde_json::to_value(value)?);
        Ok(())
    }
    fn data_dir(&self) -> Result<PathBuf, String> {
        dirs::data_dir()
            .map(|p| p.join(IDENTIFIER))
            .ok_or_else(|| "No data directory".into())
    }
    fn config_dir(&self) -> Result<PathBuf, String> {
        dirs::config_dir()
            .map(|p| p.join(IDENTIFIER))
            .ok_or_else(|| "No configuration directory".into())
    }
    fn cache_dir(&self) -> Result<PathBuf, String> {
        dirs::cache_dir()
            .map(|p| p.join(IDENTIFIER))
            .ok_or_else(|| "No cache directory".into())
    }
}
pub mod icon;
pub mod omarchy_icons;
pub mod open_dialog;
pub mod services;
