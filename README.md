# BytwX-Platform-Core

Rust platform services for the BytwX Desktop Environment.

## Responsibility

- Settings storage and infrastructure.
- Session, power, security infrastructure (Polkit integration).
- Abstraction services over standard Linux daemons: NetworkManager, PipeWire,
  UDisks2, logind.
- **Single source of truth** for D-Bus interface definitions (`interfaces/*.xml`).

## Does NOT contain

- UI, QML, application logic, packaging.

## Technology

- Language: Rust (edition 2021+), crates named `bytwx-<name>`.
- IPC: D-Bus via zbus. Bus names: `org.bytwx.<Service>`, interfaces versioned as
  `org.bytwx.<Service>.v1`.
- Build/test: Cargo. CI: GitHub Actions per `ci.yml` (see root `ARCHITECTURE.md` §5).

## Conventions

See root `ARCHITECTURE.md` §4. Rust: `rustfmt` + `clippy -D warnings` are
CI-enforced. Internal Rust types are never exposed on the bus.
