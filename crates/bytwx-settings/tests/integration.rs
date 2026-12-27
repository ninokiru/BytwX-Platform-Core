//! Integration test: real session-bus round-trip against the built daemon
//! (bytwx-settingsd). Requires a D-Bus session — CI runs this under
//! `dbus-run-session` (TESTING.md integration level).

use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn_daemon(tmpdir: &std::path::Path) -> Daemon {
    let bin = env!("CARGO_BIN_EXE_bytwx-settingsd");
    let child = Command::new(bin)
        .env("BYTWX_SETTINGS_PATH", tmpdir.join("settings.json"))
        .env("RUST_LOG", "info")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn bytwx-settingsd");
    Daemon(child)
}

#[tokio::test]
async fn settings_roundtrip_and_changed_signal() {
    // Skip (not fail) when no session bus is reachable and the test env
    // explicitly opted out of D-Bus tests.
    if std::env::var("BYTWX_SKIP_DBUS_TESTS").as_deref() == Ok("1") {
        eprintln!("skipping: BYTWX_SKIP_DBUS_TESTS=1");
        return;
    }

    let tmp = std::env::temp_dir().join(format!("bytwx-it-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let _daemon = spawn_daemon(&tmp);

    // Allow the daemon to claim its bus name.
    std::thread::sleep(Duration::from_millis(500));

    let conn = match zbus::Connection::session().await {
        Ok(c) => c,
        Err(e) => panic!("no session bus available for integration test: {e}"),
    };

    let proxy = zbus::Proxy::new(
        &conn,
        "org.bytwx.Settings",
        "/org/bytwx/Settings",
        "org.bytwx.Settings.v1",
    )
    .await
    .unwrap();

    // Track Changed signals.
    use futures_util::StreamExt;
    let changed_stream = proxy
        .receive_signal("Changed")
        .await
        .expect("subscribe to Changed");
    let mut changed_stream = changed_stream;
    let signal_task = tokio::spawn(async move {
        if let Some(msg) = changed_stream.next().await {
            let body = msg.body();
            let key: String = body.deserialize().unwrap_or_default();
            key
        } else {
            String::new()
        }
    });

    // Set then Get round-trip.
    proxy
        .call::<_, _, ()>("Set", (&"theme.mode".to_string(), &zbus::zvariant::Value::from("dark")))
        .await
        .expect("Set call");
    let value: zbus::zvariant::OwnedValue = proxy
        .call("Get", (&"theme.mode".to_string(),))
        .await
        .expect("Get call");
    let s: String = value.try_into().expect("value is string");
    assert_eq!(s, "dark");

    // The Changed signal must have arrived.
    let key = tokio::time::timeout(Duration::from_secs(5), signal_task)
        .await
        .expect("signal within timeout")
        .expect("signal task joined");
    assert_eq!(key, "theme.mode");

    // GetAll contains the key.
    let all: std::collections::HashMap<String, zbus::zvariant::OwnedValue> = proxy
        .call("GetAll", ())
        .await
        .expect("GetAll call");
    assert!(all.contains_key("theme.mode"));

    std::fs::remove_dir_all(&tmp).ok();
}
