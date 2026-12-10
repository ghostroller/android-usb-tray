# Gnirehtet relay

Copyright (C) 2017 Genymobile. This crate is distributed under the
[Apache License, Version 2.0](LICENSE).

The relay is derived from [Genymobile/gnirehtet v2.5.1](https://github.com/Genymobile/gnirehtet/tree/v2.5.1/relay-rust).
Android USB Tray previously embedded the fork revision
[`bc45b18b4863e9802e9eb35ccc059a1c4dbffaa7`](https://github.com/ghostroller/gnirehtet-dualstack/tree/bc45b18b4863e9802e9eb35ccc059a1c4dbffaa7/relay-rust),
which added managed relay lifetime and IPv6 forwarding. This workspace crate
contains the library and its tests from that revision. Android USB Tray owns
ADB session management, logging setup and shutdown. The standalone CLI and
its dependencies are omitted.
