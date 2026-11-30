# ADR 0005: Source-initiated casting — the source connects to the sink

- **Status:** Accepted (2026-11-30)
- **Date:** 2026-11-30
- **Deciders:** Biruk Yitayew

## Context

`StartCast(device)` recorded the device id and then waited for *any*
sink to connect to the source's control port. The session went to
whichever sink connected first, so the Cast button did not target the
sink the user picked (issue #18). After the Wi-Fi Direct group exists,
the two sides have to find each other on the control port (7236 by
default), and there are two ways to do that.

## Decision

**Source-initiated is the primary path: the source connects out to the
sink's control port at the sink's group address, then runs M1–M7
against that sink.** The sink's address is resolved first — from the
device record when it carries one, otherwise from the neighbour table
on the group interface once the sink has joined — and a sink that
cannot be resolved or reached fails the session with an error naming
it. Reverse-connect is kept as a fallback, not removed: `rtsp serve`
and a `cast` with no target still wait for a sink to connect, and the
handshake itself is identical either way.

## Consequences

- `StartCast(device)` means the device it was given. A second sink
  cannot steal the session by connecting first, because the source
  never listens for one in this mode.
- The daemon needs the sink's group address, which discovery never
  reports — discovery reports hardware addresses. The address comes
  from the neighbour table on the group interface, which only has an
  entry once the sink has joined and been given an address. A cast to
  a device that has not joined therefore waits (bounded, cancellable)
  and then fails naming the device, instead of silently serving
  another sink.
- The reverse-connect fallback keeps the existing test path working:
  the reference sink in `spike/18-reference-sink.py` and the mock sink
  in `spike/06-mock-sink.py` both connect out to the source, and the
  handshake regression tests depend on that shape.

## Alternatives considered

- **Reverse-connect only (the status quo).** What the WFD
  specification describes [1 §4.5.4], and the simplest shape — but it
  cannot target a device, which is the defect. Rejected as the primary
  path; kept as the fallback.
- **Source-initiated only, removing the listener.** Cleaner, but it
  would orphan the reference sink and the handshake test scripts,
  which are the only way to exercise M1–M7 without hardware. Rejected
  until a listening fake sink exists in the repo.
- **Resolving the sink's address from the DHCP lease file instead of
  the neighbour table.** Equivalent in the Group Owner case, but tied
  to whichever DHCP server the group runs; the neighbour table is
  server-independent and readable without privileges. The lease file
  remains an option if a sink ever joins without appearing in the
  neighbour table.

## References

- Issue #18 (`StartCast` does not target the device it is given)
- [`docs/research/01-miracast-wfd.md`](../research/01-miracast-wfd.md) §4.5.4
- GNOME Network Displays, which connects out to the sink — the prior
  art this decision follows
