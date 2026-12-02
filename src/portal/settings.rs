use std::collections::HashMap;
use zbus::zvariant::{OwnedValue, Value};
use zbus::{fdo, interface};

/// Provides `org.freedesktop.impl.portal.Settings` (v2) so browsers and Flatpak apps
/// receive Neuzot 0S's dark Liquid Glass appearance without GTK/Qt portals.
pub struct SettingsPortal {
    color_scheme: u32,
    contrast: u32,
    accent_color: (f64, f64, f64),
}

impl Default for SettingsPortal {
    fn default() -> Self {
        Self {
            // 1 = Prefer dark (XDG appearance spec)
            color_scheme: 1,
            // 0 = No preference
            contrast: 0,
            // Liquid Glass ice-blue accent
            accent_color: (0.38, 0.65, 0.98),
        }
    }
}

impl SettingsPortal {
    fn appearance_map(&self) -> HashMap<String, OwnedValue> {
        let mut map = HashMap::new();
        if let Ok(v) = OwnedValue::try_from(Value::from(self.color_scheme)) {
            map.insert("color-scheme".to_string(), v);
        }
        if let Ok(v) = OwnedValue::try_from(Value::from(self.contrast)) {
            map.insert("contrast".to_string(), v);
        }
        if let Ok(v) = OwnedValue::try_from(Value::from(self.accent_color)) {
            map.insert("accent-color".to_string(), v);
        }
        map
    }

    fn matches_namespace(pattern: &str, ns: &str) -> bool {
        if pattern.is_empty() || pattern == "*" {
            return true;
        }
        if let Some(prefix) = pattern.strip_suffix(".*") {
            return ns == prefix || ns.starts_with(&format!("{prefix}."));
        }
        pattern == ns
    }
}

#[interface(name = "org.freedesktop.impl.portal.Settings")]
impl SettingsPortal {
    #[zbus(property)]
    async fn version(&self) -> u32 {
        2
    }

    async fn read_all(
        &self,
        namespaces: Vec<String>,
    ) -> HashMap<String, HashMap<String, OwnedValue>> {
        let ns = "org.freedesktop.appearance";
        let include = namespaces.is_empty()
            || namespaces
                .iter()
                .any(|p| Self::matches_namespace(p, ns));
        let mut out = HashMap::new();
        if include {
            out.insert(ns.to_string(), self.appearance_map());
        }
        out
    }

    async fn read(&self, namespace: &str, key: &str) -> fdo::Result<OwnedValue> {
        self.read_one(namespace, key).await
    }

    async fn read_one(&self, namespace: &str, key: &str) -> fdo::Result<OwnedValue> {
        if namespace == "org.freedesktop.appearance" {
            if let Some(val) = self.appearance_map().remove(key) {
                return Ok(val);
            }
        }
        Err(fdo::Error::Failed(format!(
            "Requested setting not found: {namespace}.{key}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_namespace_globs() {
        assert!(SettingsPortal::matches_namespace("", "org.freedesktop.appearance"));
        assert!(SettingsPortal::matches_namespace("*", "org.freedesktop.appearance"));
        assert!(SettingsPortal::matches_namespace(
            "org.freedesktop.*",
            "org.freedesktop.appearance"
        ));
        assert!(!SettingsPortal::matches_namespace(
            "org.gnome.*",
            "org.freedesktop.appearance"
        ));
    }
}
