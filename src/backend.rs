use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use tokio::process::Command;
use tokio::sync::Notify;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerMode {
    Open,
    Save,
    Directory,
}

impl PickerMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Save => "save",
            Self::Directory => "dir",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "open" => Some(Self::Open),
            "save" => Some(Self::Save),
            "dir" => Some(Self::Directory),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PickerRequest {
    pub mode: PickerMode,
    pub title: String,
    pub start_dir: PathBuf,
    pub multiple: bool,
    pub default_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerOutcome {
    Selected(Vec<PathBuf>),
    Cancelled,
}

/// Strategy trait for FileChooser UI backends.
///
/// Phase 1: `KittyBuiltinBackend` (spawns `kitty` running `neuzot-portal picker`).
/// Phase 3 (M3): swap in `NeuzotStoreUiBackend` (Liquid Glass GUI + No-FS Object Picker)
/// without changing a single line of the D-Bus portal layer.
pub trait PickerBackend: Send + Sync {
    fn pick(
        &self,
        req: PickerRequest,
        cancel: Arc<Notify>,
    ) -> Pin<Box<dyn Future<Output = Result<PickerOutcome, String>> + Send + '_>>;
}

pub struct KittyBuiltinBackend {
    self_exe: PathBuf,
    terminal_bin: String,
}

impl KittyBuiltinBackend {
    pub fn new() -> Self {
        let self_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("neuzot-portal"));
        let terminal_bin =
            std::env::var("NEUZOT_PORTAL_TERM").unwrap_or_else(|_| "kitty".to_string());
        Self {
            self_exe,
            terminal_bin,
        }
    }
}

impl PickerBackend for KittyBuiltinBackend {
    fn pick(
        &self,
        req: PickerRequest,
        cancel: Arc<Notify>,
    ) -> Pin<Box<dyn Future<Output = Result<PickerOutcome, String>> + Send + '_>> {
        Box::pin(async move {
            let pid = std::process::id();
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let out_file = std::env::temp_dir().join(format!("neuzot-picker-{pid}-{nonce}.out"));

            let mut cmd = Command::new(&self.terminal_bin);
            cmd.arg("--class")
                .arg("neuzot-picker")
                .arg("--title")
                .arg(if req.title.is_empty() {
                    "Neuzot Picker"
                } else {
                    &req.title
                })
                .arg("-e")
                .arg(&self.self_exe)
                .arg("picker")
                .arg("--mode")
                .arg(req.mode.as_str())
                .arg("--start-dir")
                .arg(&req.start_dir)
                .arg("--out")
                .arg(&out_file);

            if req.multiple {
                cmd.arg("--multiple");
            }
            if !req.title.is_empty() {
                cmd.arg("--title").arg(&req.title);
            }
            if let Some(ref name) = req.default_name
                && !name.is_empty()
            {
                cmd.arg("--default-name").arg(name);
            }

            let mut child = cmd
                .spawn()
                .map_err(|e| format!("failed to spawn {}: {e}", self.terminal_bin))?;

            let status = tokio::select! {
                res = child.wait() => res.map_err(|e| format!("picker wait failed: {e}"))?,
                _ = cancel.notified() => {
                    let _ = child.kill().await;
                    let _ = std::fs::remove_file(&out_file);
                    return Ok(PickerOutcome::Cancelled);
                }
            };

            let raw = std::fs::read_to_string(&out_file).ok();
            let _ = std::fs::remove_file(&out_file);

            if !status.success() {
                return Ok(PickerOutcome::Cancelled);
            }

            let paths: Vec<PathBuf> = raw
                .unwrap_or_default()
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(PathBuf::from)
                .collect();

            if paths.is_empty() {
                Ok(PickerOutcome::Cancelled)
            } else {
                Ok(PickerOutcome::Selected(paths))
            }
        })
    }
}
