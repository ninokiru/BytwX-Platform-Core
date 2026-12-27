# BytwX user units

Session daemons as systemd user units (M4.9). Installed to
`/usr/lib/systemd/user/` by the Packaging repo; started via
`graphical-session.target` (wired by the session setup, M6.3).

- Daemons restart on failure; `PartOf=graphical-session.target` stops them with
  the session.
- Hardening options applied per M4.10 (`ProtectSystem=strict`; only the
  settings daemon gets `ProtectHome=read-write` for its config file).
