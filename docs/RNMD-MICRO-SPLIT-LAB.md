# RNMD Micro-Split Lab v0.1

Experimental Android-only profiles, limited by the app to YouTube with QUIC
suppression enabled. Existing profiles are unchanged.

## TCP Micro (2/4/8/16/32 B)
The first complete ClientHello is kept byte-for-byte identical and written to
the protected TCP socket in small chunks. This changes application write
boundaries, not the TLS record or handshake bytes. TCP_NODELAY is enabled on
the protected socket, but Android/Linux, offload, the modem and the network may
still coalesce writes. The app cannot promise one physical packet per write.

## TLS Micro (2/4/8/16/32 B)
The ClientHello handshake payload is split across multiple valid TLS record
headers. Every payload byte is preserved in order; record lengths are rebuilt.
This is TLS-record fragmentation, not IP fragmentation or packet injection.
The server TLS stack reassembles the handshake. A DPI that fully reassembles
TCP/TLS can still see the original SNI and ClientHello.

## Measurement
The UI counter reports application chunks or generated TLS records, never
physical packets. Compare Direct, Media TLS, Long ClientHello and the selected
micro profile on the same connection path. Judge success by sustained YouTube
video playback and byte counters, not a successful TLS probe alone.

Test Wi-Fi and mobile separately. Stop the VPN before changing profile.
No root, external proxy, remote VPN server, raw packet injection or TLS
termination is used. Do not ship these experimental modes in a public release
until real-device tests show a repeatable improvement and regression checks pass.
