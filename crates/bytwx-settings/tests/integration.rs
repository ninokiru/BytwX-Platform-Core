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
        .env("RUST_LOG", "debug")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn bytwx-settingsd");
    Daemon(child)
}

/// Fault case (user caution #3): the daemon dies mid-session. The client
/// must observe the failure as a typed error — never crash, never fake state.
#[tokio::test]
async fn daemon_death_is_observed_as_typed_error() {
    if std::env::var("BYTWX_SKIP_DBUS_TESTS").as_deref() == Ok("1") {
        eprintln!("skipping: BYTWX_SKIP_DBUS_TESTS=1");
        return;
    }

    let tmp = std::env::temp_dir().join(format!("bytwx-it-die-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let mut daemon = spawn_daemon(&tmp);
    // Give daemon more time to start and claim bus name
    std::thread::sleep(Duration::from_millis(2000));
    // Drain any startup output
    if let Some(stderr) = daemon.0.stderr.take() {
        let _ = std::io::copy(&mut std::io::BufReader::new(stderr), &mut std::io::sink());
    }
    if let Some(stdout) = daemon.0.stdout.take() {
        let _ = std::io::copy(&mut std::io::BufReader::new(stdout), &mut std::io::sink());
    }

    let conn = zbus::Connection::session().await.expect("session bus");
    let proxy = zbus::Proxy::new(
        &conn,
        "org.bytwx.Settings",
        "/org/bytwx/Settings",
        "org.bytwx.Settings.v1",
    )
    .await
    .unwrap();

    // Daemon alive: set works.
    proxy
        .call::<_, _, ()>("Set", &("k", &zbus::zvariant::Value::from(1u32)))
        .await
        .expect("Set works while daemon lives");

    // Kill the daemon — hard fault injection.
    drop(daemon);
    std::thread::sleep(Duration::from_millis(400));

    // The name disappears from the bus.
    let dbus = zbus::fdo::DBusProxy::new(&conn).await.expect("dbus proxy");
    let bus_name = zbus::names::BusName::try_from("org.bytwx.Settings").expect("valid bus name");
    let still_there = dbus.name_has_owner(bus_name).await.unwrap_or(true);
    assert!(!still_there, "daemon death must release the bus name");

    // A call now fails as a typed D-Bus error (ServiceUnknown), not a hang
    // or a fabricated success.
    let result: Result<zbus::zvariant::OwnedValue, _> = proxy.call("Get", &("k",)).await;
    assert!(result.is_err(), "Get after daemon death must error");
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
    let mut daemon = spawn_daemon(&tmp);

    // Allow the daemon to claim its bus name.
    std::thread::sleep(Duration::from_millis(2000));
    // Drain any startup output
    if let Some(stderr) = daemon.0.stderr.take() {
        let _ = std::io::copy(&mut std::io::BufReader::new(stderr), &mut std::io::sink());
    }
    if let Some(stdout) = daemon.0.stdout.take() {
        let _ = std::io::copy(&mut std::io::BufReader::new(stdout), &mut std::io::sink());
    }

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
            // The Changed signal carries (key, value) with signature 'sv'.
            // Use deserialize_unchecked to avoid strict signature matching.
            body.deserialize_unchecked::<(String, zbus::zvariant::OwnedValue)>()
                .map(|(key, _value)| key)
                .unwrap_or_default()
        } else {
            String::new()
        }
    });

    // Set then Get round-trip.
    proxy
        .call::<_, _, ()>("Set", &("theme.mode", &zbus::zvariant::Value::from("dark")))
        .await
        .expect("Set call");
    let value: zbus::zvariant::OwnedValue =
        proxy.call("Get", &("theme.mode",)).await.expect("Get call");
    let s: String = value.try_into().expect("value is string");
    assert_eq!(s, "dark");

    // The Changed signal must have arrived.
    let key = tokio::time::timeout(Duration::from_secs(5), signal_task)
        .await
        .expect("signal within timeout")
        .expect("signal task joined");
    assert_eq!(key, "theme.mode");

    // GetAll contains the key.
    let all: std::collections::HashMap<String, zbus::zvariant::OwnedValue> =
        proxy.call("GetAll", &()).await.expect("GetAll call");
    assert!(all.contains_key("theme.mode"));

    // Clean up daemon and print any stderr for debugging
    let _ = daemon.0.kill();
    if let Some(stderr) = daemon.0.stderr.take() {
        let mut reader = std::io::BufReader::new(stderr);
        let mut out = String::new();
        let _ = std::io::Read::read_to_string(&mut reader, &mut out);
        if !out.is_empty() {
            eprintln!("=== daemon stderr ===\n{}", out);
        }
    }
    std::fs::remove_dir_all(&tmp).ok();
}
