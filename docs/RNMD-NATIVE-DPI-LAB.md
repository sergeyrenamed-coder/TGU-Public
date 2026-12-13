# RNMD Native DPI Core — Research Lab v0.1

Experimental branch only. Existing Kotlin SOCKS5, TUN adapter and Android VPN
allowlist remain in use. No root, external relay or NVIDIA API.

Two manual YouTube-only profiles compare the same 2048-byte TCP_WINDOW_CLAMP
before connect: 301 (unchanged TLS bytes) and 302 (existing Media TLS for CDN).
The kernel may impose a larger minimum. The clamp necessarily affects the SYN
of all HTTPS flows within the selected app; it is raised to 65535 for non-CDN
ClientHello or after initial downstream data and a subsequent client write,
or after 16 KiB downstream. This does not renegotiate window scaling. Native
errors are surfaced; there is no silent fallback to a claimed native result.
TCP_INFO provides RTT, retransmissions, MSS, receive-space and receive threshold;
these are not measurements of the actual on-wire advertised window.

Build: install NDK 27.2.12479018 and CMake 3.22.1, fetch the existing pinned
TUN adapter, then assembleDebug and testDebugUnitTest. CI also compiles and
runs the native socket loopback test on Linux. On-device verification required.

Compare Direct, Media TLS, Native Window and Native Window + TLS against the
same observed CDN IP. Repeat playback on Wi-Fi and mobile separately. Check
actual playback and sustained traffic, not only TLS success. The native
module does not implement raw packet injection, QUIC manipulation, or a full
new transport stack. It cannot overcome a complete IP block by itself.
