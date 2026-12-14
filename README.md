# ACSWorker

A desktop ACS for firmware developers: test the TR-069 (CWMP) client of one or two devices on your
desk, on Windows and Linux. Part of the DHPLab Worker series.

**Status: 0.2.0, for Windows and Linux.** Changes: the [release notes](https://github.com/donghyunpark-dhplab/ACSWorker/releases).

## What it does

- Built-in ACS: HTTP or HTTPS (a test CA made by the app), no login, Basic or Digest. Listens on
  every address or on the one you pick from this PC's addresses.
- Device list: manufacturer, OUI, product class, serial number, last Inform, events, address.
- Parameter tree: read names and values, write a value, add and delete objects.
- Device commands: Reboot, FactoryReset, Download (a file server inside the app serves the file).
- Connection Request over HTTP, and over XMPP (TR-069 Annex K) with the built-in XMPP server.
  With XMPP on, the app sets up the XMPP account of each TR-181 device that sends an Inform; the
  values it replaces are kept in the SOAP log. A request for a device that can be called goes at
  once.
- XMPP uses TLS with the app's test CA. For a device that cannot trust it, TLS to the device can
  be turned off (a test aid: XMPP between the device and this PC is then not encrypted).
- SOAP message log: every message as sent and received, Connection Request results and XMPP
  events; exported to a file with passwords hidden. Passwords are never written to disk.

ACSWorker is a test tool for a desk, not an ACS for running a service: no fleet management, no
database, no multi-user access.

USP (TR-369) is planned for a later version of the same app.

## Build

Rust 1.96 or later.

```
cargo run -p acsworker
cargo test
```

## License

ACSWorker is licensed under either of the MIT license ([LICENSE-MIT](LICENSE-MIT)) or the Apache
License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE)), at your option.

ACSWorker uses the CWMP and XMPP parts of [Dhonomos](https://github.com/pdh0085/dhonomos) under the Apache
License, Version 2.0. Its notice is in [NOTICE](NOTICE), shipped with the app and shown in the
about window. The licenses of the other third-party software are in
[THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).

Copyright (c) 2026 DHPLab Consulting
