# BytwX — Security Standard

Normative companion to `ARCHITECTURE.md`. Status: design and enforcing
code **implemented** (L7 audit, per module).

## 0. Enforcement map (L7)

| Standard | Enforced by |
|---|---|
| §3 Polkit, original-caller subject | `bytwx-polkit::authorize_header` — Storage `Mount`/`Unmount`, Power `Suspend`/`Reboot`/`Shutdown`/`SetProfile`, Network `SetWirelessEnabled`/`ActivateConnection`/`ConnectWifi`; UDisks2/logind/NM re-check at the system bus |
| §2 strict parsers, bounded input | settingsd key grammar + 64 KiB value cap; power profiles whitelisted at the boundary; wpa-psk length bounds |
| §2 owned files, user scope | settings.json persisted 0600, atomic temp+rename |
| §4 no secrets in memory/bus/logs | PAM conversation scrubs the password copy; Wi-Fi PSK never logged, handed to NM only |
| §5 argument arrays only | archives/shellprocess fixed arrays; appindex uses `QProcess::splitCommand` (no composed shell strings) |
| §5 path canonicalization | FileModel navigate/copy/move canonicalize and validate destinations at the boundary |

## 1. Principles

- Least privilege everywhere; the desktop GUI never runs as root.
- Every privileged operation is a separate, auditable step through Polkit.
- Fail closed: on uncertainty or IPC failure, deny and report.
- Defense in depth: validate at every boundary (D-Bus, config files, user input).

## 2. Threat boundaries

| Boundary | Threat | Mitigation |
|---|---|---|
| QML → native | Malicious QML/injected code reaching system | QML sees only typed L3 wrappers; no shell, no D-Bus, no file paths straight from QML to disk |
| D-Bus caller → daemon | Unauthorized or malformed calls | Validate all inputs; typed errors; never trust client-supplied paths without canonicalization |
| Daemon → system | Excessive daemon privilege | Daemons run as the session user; elevation only via Polkit per action |
| Config/settings files | Tampering | Owned files under user scope; strict parsers, schema validation |

## 3. Privileged operations

- Pattern: UI → platform daemon → Polkit `check_auth` → system action.
- Polkit actions named `org.bytwx.<Service>.<action>` with clear descriptions.
- The daemon passes the **original caller's** subject to Polkit; it never elevates
  itself or caches authorization across unrelated callers.

## 4. Secrets and credentials

- Never on the D-Bus bus, never in logs, never in repos or CI artifacts.
- Use libsecret/keyring where user credentials are needed; GitHub Secrets for CI.
- Log security-relevant events (auth failures, Polkit denials, integrity errors)
  with structured messages, without secret values.

## 5. Input handling

- No `system()`/`QProcess::start(string)` with composed strings from user input.
  Argument arrays only; prefer native APIs over parsing CLI output.
- Canonicalize and confine all filesystem paths passed across a boundary.
- Package and update integrity: verified signatures/hashes before install
  (defined concretely with the Software Center and updates modules — planned).

## 6. Dependency hygiene

- Pinned versions in CI (`BUILD.md` §1); review new dependencies for maintenance
  and attack surface; avoid duplicating well-audited system services.
