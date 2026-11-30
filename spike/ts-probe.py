#!/usr/bin/env python3
"""Report the PSI table and PCR placement of an MPEG-TS file.

Reads a 188-byte-packet transport stream (the output of
`aethercastd media test`) and prints, one `key=value` pair per line:

  pat_program   the program number in the PAT
  pmt_pid       the PID carrying the PMT, hex
  pcr_pid       the PCR PID the PMT declares, hex
  stream        one line per elementary stream: `<pid>:<type>`, hex
  pcr_packets   `<pid>:<count>` for every PID carrying a PCR, hex
  pcr_gap_ms    max/mean gap in ms between PCRs on the declared PCR PID
  pcr_cc_frozen `<pid>` for every PCR-carrying PID whose continuity
                counter never increments (upstream tsmux emits the
                standalone PCR packets with a frozen counter; see the
                journal entry for issue #13)

It is a reporter, not a judge: it always exits 0 when the file parses,
and the caller (spike/04-media-conformance.sh) decides what passes.
Standard library only.
"""

import sys
from collections import Counter

PACKET = 188


def pid_of(packet):
    return ((packet[1] & 0x1F) << 8) | packet[2]


def adaptation_field_control(packet):
    return (packet[3] >> 4) & 0x3


def payload(packet):
    afc = adaptation_field_control(packet)
    offset = 4
    if afc in (2, 3):
        offset += 1 + packet[4]
    return packet[offset:] if afc in (1, 3) else b""


def section(packet):
    data = payload(packet)
    if not data:
        return b""
    pointer = data[0]
    return data[1 + pointer:]


def pcr_value(packet):
    # PCR is 6 bytes at the start of the adaptation field, after the
    # length byte and the flags byte.
    raw = packet[6:12]
    base = (raw[0] << 25) | (raw[1] << 17) | (raw[2] << 9) | (raw[3] << 1) | (raw[4] >> 7)
    ext = ((raw[4] & 0x01) << 8) | raw[5]
    return base * 300 + ext


def main(path):
    with open(path, "rb") as handle:
        data = handle.read()
    start = data.find(b"\x47")
    if start < 0:
        print("error: no TS sync byte found", file=sys.stderr)
        return 1
    packets = [
        data[i:i + PACKET]
        for i in range(start, len(data) - PACKET + 1, PACKET)
        if data[i] == 0x47
    ]
    if not packets:
        print("error: no complete TS packets found", file=sys.stderr)
        return 1

    pmt_pid = None
    program = None
    for packet in packets:
        if pid_of(packet) == 0:
            sec = section(packet)
            if len(sec) >= 12:
                program = (sec[8] << 8) | sec[9]
                pmt_pid = ((sec[10] & 0x1F) << 8) | sec[11]
            break
    if pmt_pid is None:
        print("error: no PAT found", file=sys.stderr)
        return 1
    print(f"pat_program={program}")
    print(f"pmt_pid=0x{pmt_pid:04x}")

    pcr_pid = None
    for packet in packets:
        if pid_of(packet) == pmt_pid:
            sec = section(packet)
            if len(sec) >= 12:
                pcr_pid = ((sec[8] & 0x1F) << 8) | sec[9]
                info_len = ((sec[10] & 0x0F) << 8) | sec[11]
                i = 12 + info_len
                while i + 5 <= len(sec) - 4:
                    stream_type = sec[i]
                    stream_pid = ((sec[i + 1] & 0x1F) << 8) | sec[i + 2]
                    es_len = ((sec[i + 3] & 0x0F) << 8) | sec[i + 4]
                    print(f"stream=0x{stream_pid:04x}:0x{stream_type:02x}")
                    i += 5 + es_len
            break
    if pcr_pid is None:
        print("error: no PMT found", file=sys.stderr)
        return 1
    print(f"pcr_pid=0x{pcr_pid:04x}")

    carrying = Counter()
    cc_seen = {}
    pcr_times = []
    for packet in packets:
        pid = pid_of(packet)
        afc = adaptation_field_control(packet)
        if afc in (2, 3) and packet[4] >= 6 and packet[5] & 0x10:
            carrying[pid] += 1
            cc_seen.setdefault(pid, []).append(packet[3] & 0x0F)
            if pid == pcr_pid:
                pcr_times.append(pcr_value(packet))
    for pid, count in sorted(carrying.items()):
        print(f"pcr_packets=0x{pid:04x}:{count}")
    for pid, ccs in sorted(cc_seen.items()):
        if len(set(ccs)) == 1:
            print(f"pcr_cc_frozen=0x{pid:04x}")
    if len(pcr_times) >= 2:
        gaps = [
            (pcr_times[i + 1] - pcr_times[i]) / 27000.0
            for i in range(len(pcr_times) - 1)
        ]
        print(
            f"pcr_gap_ms=max:{max(gaps):.1f} mean:{sum(gaps) / len(gaps):.1f}"
        )
    return 0


if __name__ == "__main__":
    if len(sys.argv) != 2:
        print(f"usage: {sys.argv[0]} <stream.ts>", file=sys.stderr)
        sys.exit(2)
    sys.exit(main(sys.argv[1]))
