//! Central Polkit helper for all BytwX platform daemons (Phase-4 M4.6).
//!
//! Implements the privileged-operation pattern from SECURITY.md §3:
//! - the daemon resolves the ORIGINAL CALLER's pid/uid from the session bus
//!   (server-side credential lookup, never message payload),
//! - passes that subject to Polkit,
//! - never elevates itself, never caches authorization across callers,
//! - fails closed on any uncertainty (SECURITY.md §1).
//!
//! Every check emits an audit line tagged `bytwx::security` (via bytwx-log).

use std::collections::HashMap;
use zbus::proxy;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, StructureBuilder, Value};

/// Polkit result per SECURITY.md §1: fail closed on any uncertainty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Authorization {
    Allowed,
    Denied,
}

#[proxy(
    interface = "org.freedesktop.PolicyKit1.Authority",
    default_service = "org.freedesktop.PolicyKit1",
    default_path = "/org/freedesktop/PolicyKit1/Authority"
)]
trait PolkitAuthority {
    #[zbus(name = "CheckAuthorization")]
    fn check_authorization(
        &self,
        subject: &Value<'_>,
        action_id: &str,
        details: &HashMap<String, String>,
        flags: u32,
        cancellation_id: &str,
    ) -> zbus::Result<(bool, OwnedObjectPath, OwnedValue)>;
}

/// Action ids owned by BytwX (SECURITY.md §3). All start with `org.bytwx.`.
pub fn is_bytwx_action(action_id: &str) -> bool {
    action_id.starts_with("org.bytwx.")
}

/// Check whether the session-bus caller (unique name, e.g. ":1.42") is
/// authorized for `action_id`. `session_connection` is the daemon's own
/// session-bus connection, used to resolve the caller's credentials.
pub async fn check_authorization(
    session_connection: &zbus::Connection,
    caller_unique_name: &str,
    action_id: &str,
) -> Authorization {
    if !is_bytwx_action(action_id) {
        bytwx_log::security_event(&format!("polkit: rejected non-bytwx action {action_id}"));
        return Authorization::Denied;
    }

    // Resolve the caller's pid/uid server-side (SECURITY.md §2: never trust
    // client-supplied identity).
    let pid = match resolve_pid(session_connection, caller_unique_name).await {
        Ok(pid) => pid,
        Err(e) => {
            bytwx_log::security_event(&format!(
                "polkit: cannot resolve caller {caller_unique_name} for {action_id}: {e}"
            ));
            return Authorization::Denied;
        }
    };

    // Subject: ("unix-process", {"pid": u32, "start-time": u64}).
    // start-time (field 22 of /proc/<pid>/stat) pins the subject to this exact
    // process instance so a recycled pid cannot inherit an authorization.
    // When /proc is unavailable we pass 0, which Polkit treats as "unknown".
    let start_time = read_pid_start_time(pid).unwrap_or(0);
    let mut subject_details: HashMap<String, Value<'_>> = HashMap::new();
    subject_details.insert("pid".to_string(), Value::from(pid));
    subject_details.insert("start-time".to_string(), Value::from(start_time));
    let subject = Value::Structure(
        StructureBuilder::new()
            .append_field(Value::from("unix-process".to_string()))
            .append_field(Value::from(subject_details))
            .build()
            .expect("a two-field subject structure is never empty"),
    );

    let system = match zbus::Connection::system().await {
        Ok(c) => c,
        Err(e) => {
            bytwx_log::security_event(&format!(
                "polkit: system bus unavailable for {action_id}: {e}"
            ));
            return Authorization::Denied;
        }
    };

    let authority = match PolkitAuthorityProxy::new(&system).await {
        Ok(a) => a,
        Err(e) => {
            bytwx_log::security_event(&format!(
                "polkit: authority proxy failed for {action_id}: {e}"
            ));
            return Authorization::Denied;
        }
    };

    // Flags: 1 = AllowUserInteraction (prompt the user via a polkit agent).
    let details: HashMap<String, String> = HashMap::new();
    match authority
        .check_authorization(&subject, action_id, &details, 1, caller_unique_name)
        .await
    {
        Ok((allowed, _, _)) if allowed => Authorization::Allowed,
        Ok(_) => {
            bytwx_log::security_event(&format!(
                "polkit denial: {action_id} for {caller_unique_name} (pid {pid})"
            ));
            Authorization::Denied
        }
        Err(e) => {
            bytwx_log::security_event(&format!(
                "polkit: check failed for {action_id}: {e} — failing closed"
            ));
            Authorization::Denied
        }
    }
}

async fn resolve_pid(connection: &zbus::Connection, caller: &str) -> Result<u32, String> {
    use zbus::fdo::DBusProxy;
    use zbus::names::BusName;
    let dbus = DBusProxy::new(connection)
        .await
        .map_err(|e| e.to_string())?;
    let name = BusName::try_from(caller).map_err(|e| e.to_string())?;
    dbus.get_connection_unix_process_id(name)
        .await
        .map_err(|e| e.to_string())
}

/// One-call guard for D-Bus methods that carry a privileged action: resolves
/// the caller from the message header (SECURITY.md §3 — never the payload)
/// and enforces `action_id`. Denied / unresolvable → AccessDenied (§1 fail
/// closed). Every daemon method touching the system bus calls this first.
pub async fn authorize_header(
    session_connection: &zbus::Connection,
    header: &zbus::message::Header<'_>,
    action_id: &str,
) -> Result<(), zbus::fdo::Error> {
    let caller = header
        .sender()
        .ok_or_else(|| zbus::fdo::Error::Failed("missing caller identity".into()))?
        .to_string();
    match check_authorization(session_connection, &caller, action_id).await {
        Authorization::Allowed => Ok(()),
        Authorization::Denied => Err(zbus::fdo::Error::AccessDenied("denied by policy".into())),
    }
}

/// Read process start time (field 22 of /proc/<pid>/stat, in clock ticks).
/// Returns None when the file cannot be read or parsed (e.g. process exited).
fn read_pid_start_time(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The comm field is parenthesised and may contain spaces or ')'; fields
    // after the LAST ')' are fixed: index 19 (0-based) is field 22 = starttime.
    let after_comm = stat.rsplit_once(')')?.1;
    after_comm.split_whitespace().nth(19)?.parse::<u64>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_id_namespacing() {
        assert!(is_bytwx_action("org.bytwx.Storage.Mount"));
        assert!(is_bytwx_action("org.bytwx.Session.PowerManagement"));
        assert!(!is_bytwx_action("org.freedesktop.policykit.exec"));
        assert!(!is_bytwx_action(""));
    }
}
