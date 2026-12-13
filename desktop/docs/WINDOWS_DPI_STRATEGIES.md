# RNMD Windows strategy research — 14 December 2026

## Findings and scope
- WinDivert driver open/close succeeded on the user's Windows device.
- Our explicit Rust TCP proxy loads the unmodified example.com control.
- YouTube's ~1955-byte ClientHello was recognized, then the local browser reset
  its connection; no server response was observed. This does not identify the
  network intermediary or prove a particular censorship mechanism.
- Packet-level splitting and TLS record fragmentation are distinct. A packet
  backend must handle TCP retransmission, reassembly and sequence consistency.
- A successful HTTP header test is not a successful media/voice test.

## Sources reviewed (upstream)
- GoodbyeDPI: https://github.com/ValdikSS/GoodbyeDPI — Apache-2.0 author code;
  packet backend via WinDivert, passive and active DPI families.
- ByeDPI: https://github.com/hufrea/byedpi — MIT author code; SOCKS stream
  backend and failure-triggered profile grouping; OS-specific limitations.
- Zapret 1: https://github.com/bol-van/zapret/blob/master/docs/readme.en.md —
  MIT, legacy reference; project declares v1 EOL.
- Zapret 2 v1.0.9: https://github.com/bol-van/zapret2/blob/v1.0.9/docs/manual.en.md
  — MIT author code; protocol recognition, filtering and programmable Lua
  strategies are separated. Review third-party dependency licenses independently.
- Standard test library: https://github.com/bol-van/zapret2/tree/v1.0.9/blockcheck2.d/standard
- Pinned Windows bundle: https://github.com/bol-van/zapret-win-bundle/tree/12ca9245f2bac518ad412268e1387698f12e89d5

## Families (not every permutation)
| Family | Layer | TGU status | What to measure |
|---|---|---|---|
| Direct | TCP stream | implemented control | baseline TCP/TLS/HTTP |
| TLS record split / Micro | TLS stream | native Rust lab | actual browser TLS and media |
| Combined SNI | TLS + socket writes | native Rust lab | SNI recognition, TLS response |
| MultiSplit | TCP packet | reference selectable | browser response and retransmission |
| MultiDisorder | TCP packet | reference selectable | stability and latency |
| Fake | TCP packet | reference selectable | response vs baseline |
| FakeDsplit | TCP packet | reference selectable | valid TLS and regression |
| FakeDdisorder | TCP packet | reference selectable | valid TLS and regression |
| HostFakeSplit | TCP packet | reference selectable | target-only behavior |
| Fake + MultiDisorder | TCP packet | reference selectable | combined effect |
| TCP sequence overlap | TCP packet | research | retransmission and receiver consistency |
| TTL / AutoTTL, checksum, timestamp, sequence, options variants | TCP/IP | research | route-dependent safety and compatibility |
| SYN data, window control | TCP | research | handshake behavior; avoid broad scope |
| OOB / urgent data | TCP | research | application and OS compatibility |
| HTTP header variations | HTTP/1.x | research | unencrypted HTTP only |
| IP fragmentation / IPv6 extension headers | IP | research | route, MTU and IPv6 compatibility |
| QUIC Initial handling | UDP | research | HTTP/3 and fallback |
| Discord STUN/voice | UDP | research | actual voice connection, separate from web |
| Adaptive profiles / failure detector | policy | research | repeated failures, false positives, rollback |
| DNS behavior | DNS | separate diagnostic | distinguish DNS from transport problems |

No universal working profile can be inferred from documentation alone. The reference
profiles use a bounded, fixed set of upstream Lua functions, not a complete combinatorial
search. No upstream Lua code is copied into TGU, and the optional external bundle is
obtained by the user. Do not claim ownership of upstream code. If redistributing
later, audit MIT notices, WinDivert licensing and Cygwin source obligations.

## Acceptance matrix
For every candidate: test Direct control, then each candidate in isolation. Record
OS, IPv4/IPv6, network type, browser, profile ID, HTTPS outcome, first successful
video frame, 1080p/1440p playback, Shorts, Discord web/native/voice separately, and
any broken control sites. Repeat after reconnect, before selecting a stable default.
Run the same matrix on multiple networks. Do not infer native Discord or QUIC
success from TCP HTTPS results. No credentials, browsing history or raw traffic
should be collected for community telemetry. Only the user's actual tests can
validate the target network; build CI validates compilation/unit tests only.

For further study, the upstream Windows bundle contains BlockCheck2 standard and
large-ClientHello variants. Run independently with other DPI engines stopped.
Avoid modifying system security settings or using unknown binary distributions.

## Integration decision
Maintain separate native stream and reference packet engines during the lab.
Move validated methods to a native RNMD packet backend only after local tests;
the reference process is not a proprietary implementation. The release criteria
are license compliance, predictable process cleanup, bounded domain scope, no
global proxy changes, and documented regression tests. No merge to main yet.
