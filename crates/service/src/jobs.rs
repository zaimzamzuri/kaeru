//! Copying, backups and everything else that is not about folders in step.

use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast::Sender;

#[cfg(windows)]
#[derive(Clone)]
pub struct Jobs(Arc<engine::Engine>);

#[cfg(windows)]
impl Jobs {
    /// Whatever happens is told to everybody who listens.
    pub fn open(data: &Path, own: &Path, tell: Sender<Arc<str>>) -> Result<Jobs, String> {
        let engine = engine::Engine::open_on(data, own)?;
        let heard = engine.listen();
        std::thread::spawn(move || {
            for event in heard {
                let last = matches!(event, engine::Happened::End);
                if tell.receiver_count() > 0
                    && let Ok(line) = serde_json::to_string(&event)
                {
                    let _ = tell.send(line.into());
                }
                if last {
                    return;
                }
            }
        });
        Ok(Jobs(engine))
    }
    pub fn call(&self, what: &str, args: &Value) -> Result<Value, String> {
        self.0.call(what, args)
    }
    pub fn clips(&self) -> &engine::clips::Clips {
        self.0.clips()
    }
    pub fn has_timetable(&self) -> bool {
        self.0.has_timetable()
    }
    pub fn is_idle(&self) -> bool {
        self.0.is_idle()
    }
    pub fn close(&self) {
        self.0.close();
    }
}

/// So far only Windows has them. Whoever asks for one of them hears that.
#[cfg(not(windows))]
#[derive(Clone)]
pub struct Jobs(Arc<Path>);

#[cfg(not(windows))]
impl Jobs {
    pub fn open(data: &Path, _: &Path, _: Sender<Arc<str>>) -> Result<Jobs, String> {
        Ok(Jobs(data.into()))
    }
    pub fn call(&self, what: &str, _: &Value) -> Result<Value, String> {
        match what {
            "hello" => Ok(serde_json::json!({ "version": engine::VERSION, "data": &*self.0 })),
            _ => Err(format!("Kaeru for {} cannot do this yet.", platform::SYSTEM)),
        }
    }
    pub fn has_timetable(&self) -> bool {
        false
    }
    pub fn is_idle(&self) -> bool {
        true
    }
    pub fn close(&self) {}
}
