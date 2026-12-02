use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Notify;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};
use zbus::{Connection, interface};

use crate::backend::{PickerBackend, PickerMode, PickerOutcome, PickerRequest};
use crate::uri::{filename_from_bytes, path_to_file_uri, resolve_start_dir};

const RESPONSE_OK: u32 = 0;
const RESPONSE_CANCELLED: u32 = 1;
const RESPONSE_ERROR: u32 = 2;

struct PortalRequest {
    cancel: Arc<Notify>,
}

#[interface(name = "org.freedesktop.impl.portal.Request")]
impl PortalRequest {
    async fn close(&self) {
        self.cancel.notify_one();
    }
}

pub struct FileChooserPortal {
    backend: Arc<dyn PickerBackend>,
}

impl FileChooserPortal {
    pub fn new(backend: Arc<dyn PickerBackend>) -> Self {
        Self { backend }
    }

    async fn run_picker(
        &self,
        conn: &Connection,
        handle: ObjectPath<'_>,
        req: PickerRequest,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let cancel = Arc::new(Notify::new());
        let registered = conn
            .object_server()
            .at(
                handle.clone(),
                PortalRequest {
                    cancel: Arc::clone(&cancel),
                },
            )
            .await
            .unwrap_or(false);

        let mode = req.mode;
        let result = self.backend.pick(req, cancel).await;

        if registered {
            let _ = conn.object_server().remove::<PortalRequest, _>(handle).await;
        }

        match result {
            Ok(PickerOutcome::Selected(paths)) => {
                if mode == PickerMode::Save {
                    for p in &paths {
                        crate::store_client::register_saved_path_async(conn, p).await;
                    }
                }
                let uris: Vec<String> = paths.iter().map(|p| path_to_file_uri(p)).collect();
                let mut results: HashMap<String, OwnedValue> = HashMap::new();
                if let Ok(val) = OwnedValue::try_from(Value::from(uris)) {
                    results.insert("uris".to_string(), val);
                }
                (RESPONSE_OK, results)
            }
            Ok(PickerOutcome::Cancelled) => (RESPONSE_CANCELLED, HashMap::new()),
            Err(err) => {
                eprintln!("[neuzot-portal] picker error: {err}");
                (RESPONSE_ERROR, HashMap::new())
            }
        }
    }
}

fn opt_bool(options: &HashMap<String, OwnedValue>, key: &str) -> bool {
    options
        .get(key)
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false)
}

fn opt_string(options: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    options
        .get(key)
        .and_then(|v| <&str>::try_from(v).ok())
        .map(ToString::to_string)
}

fn opt_bytes(options: &HashMap<String, OwnedValue>, key: &str) -> Option<Vec<u8>> {
    options.get(key).and_then(|v| Vec::<u8>::try_from(v.clone()).ok())
}

#[interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooserPortal {
    async fn open_file(
        &self,
        #[zbus(connection)] conn: &Connection,
        handle: ObjectPath<'_>,
        _app_id: &str,
        _parent_window: &str,
        title: &str,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let directory = opt_bool(&options, "directory");
        let multiple = opt_bool(&options, "multiple");
        let folder = opt_bytes(&options, "current_folder");
        let start_dir = resolve_start_dir(folder.as_deref(), None);

        let req = PickerRequest {
            mode: if directory {
                PickerMode::Directory
            } else {
                PickerMode::Open
            },
            title: title.to_string(),
            start_dir,
            multiple,
            default_name: None,
        };
        self.run_picker(conn, handle, req).await
    }

    async fn save_file(
        &self,
        #[zbus(connection)] conn: &Connection,
        handle: ObjectPath<'_>,
        _app_id: &str,
        _parent_window: &str,
        title: &str,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let folder = opt_bytes(&options, "current_folder");
        let file = opt_bytes(&options, "current_file");
        let start_dir = resolve_start_dir(folder.as_deref(), file.as_deref());
        let default_name = opt_string(&options, "current_name")
            .or_else(|| filename_from_bytes(file.as_deref()));

        let req = PickerRequest {
            mode: PickerMode::Save,
            title: title.to_string(),
            start_dir,
            multiple: false,
            default_name,
        };
        self.run_picker(conn, handle, req).await
    }

    async fn save_files(
        &self,
        #[zbus(connection)] conn: &Connection,
        handle: ObjectPath<'_>,
        _app_id: &str,
        _parent_window: &str,
        title: &str,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let folder = opt_bytes(&options, "current_folder");
        let start_dir = resolve_start_dir(folder.as_deref(), None);

        let req = PickerRequest {
            mode: PickerMode::Directory,
            title: title.to_string(),
            start_dir,
            multiple: false,
            default_name: None,
        };
        self.run_picker(conn, handle, req).await
    }
}
