//! Integration test: real session-bus round-trip against the built daemon
//! (bytwx-settingsd). Requires a D-Bus session — CI runs this under
//! `dbus-run-session` (TESTING.md integration level).

use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Both tests use the same well-known bus name; run their daemon phases one
/// at a time or the losing daemon exits and the winner's client crosses
/// session boundaries (observed as spurious failures under parallel cargo
/// test). Async mutex so the guard may be held across awaits.
fn bus_slot() -> &'static tokio::sync::Mutex<()> {
    static SLOT: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    SLOT.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// Log capture that must never block the test: a background thread drains
/// the child's stderr/stdout to a shared buffer until EOF (child exit).
/// Synchronous `io::copy` to EOF from the test thread deadlocks while the
/// daemon keeps the pipe open.
struct LogCapture {
    handle: Option<std::thread::JoinHandle<()>>,
    buffer: Arc<Mutex<String>>,
}

impl LogCapture {
    fn spawn(child: &mut Child) -> LogCapture {
        let buffer = Arc::new(Mutex::new(String::new()));
        let stderr = child.stderr.take();
        let stdout = child.stdout.take();
        let buf = Arc::clone(&buffer);
        let handle = std::thread::spawn(move || {
            use std::io::Read;
            if let Some(mut s) = stderr {
                let mut tmp = Vec::new();
                let _ = s.read_to_end(&mut tmp);
                if let Ok(text) = String::from_utf8(tmp) {
                    buf.lock().unwrap().push_str(&text);
                }
            }
            if let Some(mut s) = stdout {
                let mut tmp = Vec::new();
                let _ = s.read_to_end(&mut tmp);
                if let Ok(text) = String::from_utf8(tmp) {
                    buf.lock().unwrap().push_str(&text);
                }
            }
        });
        LogCapture {
            handle: Some(handle),
            buffer,
        }
    }

    fn dump(&self) {
        let text = self.buffer.lock().unwrap().clone();
        if !text.trim().is_empty() {
            eprintln!("=== daemon output ===\n{text}");
        }
    }
}

impl Drop for LogCapture {
    fn drop(&mut self) {
        // The Daemon drop above killed the child, so the pipes reach EOF and
        // the drain thread finishes promptly.
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        self.dump();
    }
}

fn spawn_daemon(tmpdir: &std::path::Path) -> (Daemon, LogCapture) {
    let bin = env!("CARGO_BIN_EXE_bytwx-settingsd");
    let mut child = Command::new(bin)
        .env("BYTWX_SETTINGS_PATH", tmpdir.join("settings.json"))
        .env("RUST_LOG", "debug")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn bytwx-settingsd");
    let capture = LogCapture::spawn(&mut child);
    (Daemon(child), capture)
}

/// Fault case (user caution #3): the daemon dies mid-session. The client
/// must observe the failure as a typed error — never crash, never fake state.
#[tokio::test]
async fn daemon_death_is_observed_as_typed_error() {
    if std::env::var("BYTWX_SKIP_DBUS_TESTS").as_deref() == Ok("1") {
        eprintln!("skipping: BYTWX_SKIP_DBUS_TESTS=1");
        return;
    }
    let _slot = bus_slot().lock().await;

    let tmp = std::env::temp_dir().join(format!("bytwx-it-die-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let (daemon, _logs) = spawn_daemon(&tmp);
    // Give the daemon time to start and claim the bus name.
    std::thread::sleep(Duration::from_millis(1500));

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
    let _slot = bus_slot().lock().await;

    let tmp = std::env::temp_dir().join(format!("bytwx-it-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let (daemon, logs) = spawn_daemon(&tmp);

    // Allow the daemon to claim its bus name.
    std::thread::sleep(Duration::from_millis(1500));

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
    // Debug surface for CI: if the round-trip ever carries a non-string
    // variant again, the log shows the actual variant (not just the
    // conversion error).
    eprintln!("Get(theme.mode) => {:?}", value);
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

    // Clean up: kill the daemon FIRST (LogCapture's drain thread needs the
    // pipes to reach EOF), then join the drain thread and print the output.
    drop(daemon);
    drop(logs);
    std::fs::remove_dir_all(&tmp).ok();
}
