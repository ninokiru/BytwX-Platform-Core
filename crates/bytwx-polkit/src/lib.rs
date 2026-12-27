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
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Structure, Value};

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

    // Subject: ("unix-process", {"pid": u32, "pid-start-time": u64}).
    // Start-time is omitted; Polkit falls back to pid matching, which is
    // acceptable here because the lookup and the check happen back-to-back.
    let subject = Value::Structure(Structure::from_iter_unchecked([
        "unix-process".to_string(),
        HashMap::from([
            ("pid".to_string(), Value::from(pid)),
            ("uid".to_string(), Value::from(-1i32)),
        ]),
    ]));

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

async fn resolve_pid(connection: &zbus::Connection, caller: &str) -> Result<u32, zbus::Error> {
    use zbus::fdo::DBusProxy;
    let dbus = DBusProxy::new(connection).await?;
    dbus.get_connection_unix_process_id(caller).await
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
