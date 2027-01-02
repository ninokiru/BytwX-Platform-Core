//! bytwx-settingsd — D-Bus daemon for org.bytwx.Settings.v1 (Phase-4 M4.1).
//!
//! Serves the versioned interface defined in interfaces/org.bytwx.Settings.v1.xml.
//! Persistence lives in the bytwx-settings core library (unit-tested there).

use bytwx_log::init as init_logging;
use bytwx_settings::Settings;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use zbus::object_server::SignalEmitter;
use zbus::{connection, interface, zvariant::Value};

const BUS_NAME: &str = "org.bytwx.Settings";
const OBJECT_PATH: &str = "/org/bytwx/Settings";

/// Convert a persisted JSON value into a D-Bus variant value.
/// D-Bus has no null type; JSON null is exposed as an empty string.
fn json_to_value(v: &serde_json::Value) -> Value<'static> {
    match v {
        serde_json::Value::Null => Value::from(String::new()),
        serde_json::Value::Bool(b) => Value::from(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                if let Ok(small) = i32::try_from(i) {
                    Value::from(small)
                } else {
                    Value::from(i)
                }
            } else if let Some(u) = n.as_u64() {
                Value::from(u)
            } else {
                Value::from(n.as_f64().unwrap_or(0.0))
            }
        }
        serde_json::Value::String(s) => Value::from(s.clone()),
        serde_json::Value::Array(a) => {
            Value::from(a.iter().map(json_to_value).collect::<Vec<Value<'static>>>())
        }
        serde_json::Value::Object(o) => {
            let map: HashMap<String, Value<'static>> = o
                .iter()
                .map(|(k, v)| (k.clone(), json_to_value(v)))
                .collect();
            Value::from(map)
        }
    }
}

/// Convert a D-Bus variant value into a persisted JSON value.
///
/// We must NOT use `serde_json::to_value(&Value)` here: zvariant's `Serialize`
/// impl for `Value` emits a two-field struct (`signature`, `value`) which
/// serde_json turns into `{"signature":"s","value":"..."}` instead of the
/// actual value. Walking the enum explicitly keeps the JSON representation
/// identical to what `json_to_value` expects on the way back out.
fn value_to_json(v: &Value<'_>) -> serde_json::Value {
    use serde_json::Value as Json;
    match v {
        Value::U8(n) => Json::from(*n),
        Value::Bool(b) => Json::from(*b),
        Value::I16(n) => Json::from(*n),
        Value::U16(n) => Json::from(*n),
        Value::I32(n) => Json::from(*n),
        Value::U32(n) => Json::from(*n),
        Value::I64(n) => Json::from(*n),
        Value::U64(n) => Json::from(*n),
        Value::F64(n) => serde_json::Number::from_f64(*n)
            .map(Json::Number)
            .unwrap_or(Json::Null),
        Value::Str(s) => Json::from(s.as_str()),
        Value::Signature(s) => Json::from(s.to_string()),
        Value::ObjectPath(p) => Json::from(p.to_string()),
        Value::Value(inner) => value_to_json(inner),
        Value::Array(a) => Json::Array(a.iter().map(value_to_json).collect()),
        Value::Structure(s) => Json::Array(s.fields().iter().map(value_to_json).collect()),
        Value::Dict(d) => {
            let mut map = serde_json::Map::new();
            for (k, val) in d.iter() {
                let key = match k {
                    Value::Str(s) => s.to_string(),
                    Value::Signature(s) => s.to_string(),
                    Value::ObjectPath(p) => p.to_string(),
                    other => format!("{other:?}"),
                };
                map.insert(key, value_to_json(val));
            }
            Json::Object(map)
        }
        // Fd on unix / Maybe with gvariant: not representable in settings JSON.
        #[allow(unreachable_patterns)]
        _ => Json::Null,
    }
}

struct SettingsIface {
    state: Arc<Mutex<Settings>>,
    path: PathBuf,
}

/// Key validation at the D-Bus boundary (SECURITY.md §2: validate all
/// inputs). Keys are `namespace.name` style, bounded length, restricted
/// alphabet — the store is not a general filesystem.
fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_' || b == b'/')
        && !key.starts_with('/')
}

/// Bound the persisted payload so one caller cannot grow settings.json
/// without limit (SECURITY.md §2: strict parsers).
const MAX_VALUE_JSON_BYTES: usize = 64 * 1024;

#[interface(name = "org.bytwx.Settings.v1")]
impl SettingsIface {
    fn get(&self, key: &str) -> Result<Value<'_>, zbus::fdo::Error> {
        self.state
            .lock()
            .unwrap()
            .get(key)
            .map(json_to_value)
            .ok_or_else(|| zbus::fdo::Error::UnknownObject(key.to_string()))
    }

    async fn set(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        key: String,
        value: zbus::zvariant::OwnedValue,
    ) -> Result<(), zbus::fdo::Error> {
        if !valid_key(&key) {
            return Err(zbus::fdo::Error::InvalidArgs(format!(
                "invalid settings key: {key:?}"
            )));
        }
        let value: Value<'static> = value.into();
        let json = value_to_json(&value);
        if serde_json::to_vec(&json).map_or(true, |b| b.len() > MAX_VALUE_JSON_BYTES) {
            return Err(zbus::fdo::Error::InvalidArgs(
                "settings value too large".into(),
            ));
        }
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.set(&key, json);
            state
                .save(&self.path)
                .map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?;
        }
        emitter
            .changed(&key, &value)
            .await
            .map_err(zbus::fdo::Error::ZBus)?;
        tracing::info!(key = %key, "settings changed");
        Ok(())
    }

    fn get_all(&self) -> Result<HashMap<String, Value<'_>>, zbus::fdo::Error> {
        // Snapshot keys first to avoid holding the lock while iterating.
        let keys: Vec<String> = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .map(String::from)
            .collect();
        let mut out = HashMap::new();
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        for key in keys {
            if let Some(v) = state.get(&key) {
                out.insert(key, json_to_value(v));
            }
        }
        Ok(out)
    }

    #[zbus(signal)]
    async fn changed(
        signal_ctxt: &SignalEmitter<'_>,
        key: &str,
        value: &Value<'_>,
    ) -> zbus::Result<()>;

    #[zbus(property)]
    fn schema_version(&self) -> u32 {
        1
    }
}

fn default_path() -> PathBuf {
    if let Ok(p) = std::env::var("BYTWX_SETTINGS_PATH") {
        return PathBuf::from(p);
    }
    let config = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .ok()
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .filter(|h| !h.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })
        .unwrap_or_else(|| PathBuf::from("/tmp/bytwx-config"));
    config.join("bytwx").join("settings.json")
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();
    let path = default_path();
    let state = Arc::new(Mutex::new(Settings::load(&path)?));
    tracing::info!(path = %path.display(), "settings daemon starting");

    let conn = connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(
            OBJECT_PATH,
            SettingsIface {
                state,
                path: path.clone(),
            },
        )?
        .build()
        .await?;

    // Park the async task forever; never block the tokio runtime thread with
    // thread::sleep, or the connection executor stops serving requests.
    futures_util::future::pending::<()>().await;
    drop(conn);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn key_grammar_rejects_out_of_contract() {
        // SECURITY.md §2: keys validated at the boundary.
        assert!(valid_key("theme.mode"));
        assert!(valid_key("power/limits/max"));
        assert!(valid_key("ui_x-1.name"));
        assert!(!valid_key("")); // empty
        assert!(!valid_key("/absolute")); // no leading slash
        assert!(!valid_key("bad key with spaces")); // restricted alphabet
        assert!(!valid_key("bad;rm -rf")); // no shell metacharacters
        let long = "a".repeat(129);
        assert!(!valid_key(&long), "keys over 128 chars rejected");
        let ok = "a".repeat(128);
        assert!(valid_key(&ok));
    }

    #[test]
    fn value_cap_is_bounded() {
        assert!(MAX_VALUE_JSON_BYTES == 64 * 1024);
    }

    #[test]
    fn json_value_round_trip_for_scalars() {
        for original in [json!("dark"), json!(true), json!(42), json!(-7), json!(2.5)] {
            let dbus = json_to_value(&original);
            assert_eq!(value_to_json(&dbus), original);
        }
    }

    #[test]
    fn json_value_round_trip_for_containers() {
        let original = json!({"a": 1, "b": [true, "x", {"c": null}]});
        let dbus = json_to_value(&original);
        let back = value_to_json(&dbus);
        // JSON null is mapped to an empty string on D-Bus (no null type).
        assert_eq!(back["a"], json!(1));
        assert_eq!(back["b"][0], json!(true));
        assert_eq!(back["b"][1], json!("x"));
        assert_eq!(back["b"][2]["c"], json!(""));
    }

    #[test]
    fn string_value_is_not_wrapped_in_signature_struct() {
        let v = Value::from("dark");
        assert_eq!(value_to_json(&v), json!("dark"));
    }
}
