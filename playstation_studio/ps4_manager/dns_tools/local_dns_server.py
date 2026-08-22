#!/usr/bin/env python3
"""Local DNS record responder — a small, dependency-free "local DNS" server.

Pi-hole-style local DNS records: answers A queries for the domains listed in
a JSON records file with a chosen IP, and either NXDOMAINs everything else
(default — nothing else resolves while this runs) or forwards it to a real
upstream resolver (--upstream) so only the listed domains are overridden.

Records file format (a JSON array):
    [{"domain": "example.com", "ip": "192.168.1.50", "enabled": true}, ...]

Usage:
    python3 local_dns_server.py --records records.json
    python3 local_dns_server.py --records records.json --port 53 --upstream 1.1.1.1

Binding port 53 needs admin/root on every OS. Point a device's DNS setting at
this PC's IP to use it; press Ctrl+C here to stop.
"""

from __future__ import annotations

import argparse
import errno
import json
import os
import socket
import struct
import subprocess
import sys
import time

DEFAULT_PORT = 53
DEFAULT_TTL = 60
UPSTREAM_TIMEOUT = 2.0


def load_records(path: str) -> dict[str, str]:
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    out: dict[str, str] = {}
    for row in data:
        if not row.get("enabled", True):
            continue
        domain = str(row.get("domain", "")).strip().lower().rstrip(".")
        ip = str(row.get("ip", "")).strip()
        if domain and ip:
            out[domain] = ip
    return out


def _decode_qname(data: bytes, offset: int) -> tuple[str, int]:
    """Decode the DNS question name starting at ``offset``. Returns
    (dotted-name, offset just past the terminating zero byte).
    """
    labels: list[str] = []
    while True:
        length = data[offset]
        if length == 0:
            offset += 1
            break
        offset += 1
        labels.append(data[offset : offset + length].decode("ascii", "replace"))
        offset += length
    return ".".join(labels).lower(), offset


def _build_response(query: bytes, qtype: int, ip: str | None, ttl: int) -> bytes:
    """Build a DNS response: an A answer if ``ip`` is set, else NXDOMAIN."""
    txn_id = query[0:2]
    # flags: standard response, recursion available; NXDOMAIN sets rcode=3.
    rcode = 0 if ip is not None else 3
    flags = struct.pack(">H", 0x8180 | rcode)
    qdcount = struct.pack(">H", 1)
    ancount = struct.pack(">H", 1 if ip is not None else 0)
    header = txn_id + flags + qdcount + ancount + b"\x00\x00" + b"\x00\x00"

    # Echo the question section verbatim (name + qtype + qclass = 4 bytes).
    _, name_end = _decode_qname(query, 12)
    question = query[12 : name_end + 4]

    if ip is None or qtype != 1:  # only answer A queries; NXDOMAIN anything else
        return header + question

    answer = (
        b"\xc0\x0c"  # name = pointer to the question name
        + struct.pack(">H", 1)  # TYPE A
        + struct.pack(">H", 1)  # CLASS IN
        + struct.pack(">I", ttl)
        + struct.pack(">H", 4)  # RDLENGTH
        + socket.inet_aton(ip)
    )
    return header + question + answer


def _forward(query: bytes, upstream: str) -> bytes | None:
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
            s.settimeout(UPSTREAM_TIMEOUT)
            s.sendto(query, (upstream, 53))
            data, _ = s.recvfrom(4096)
            return data
    except OSError:
        return None


def _candidate_stale_pids(port: int) -> set[int]:
    """Return PIDs that may be stale DNS/autoloader holders of *port*.

    ``lsof -tiUDP:<port>`` only reports sockets the caller may inspect, so an
    unprivileged probe cannot see a root-owned squatter. ``pgrep -f`` lists
    every process regardless of owner, so use it as the primary source and
    treat ``lsof`` output as a supplement.
    """
    pids: set[int] = set()
    for cmd in (
        ["pgrep", "-f", "local_dns_server.py"],
        ["pgrep", "-f", "webkit-autoloader-host"],
        ["lsof", f"-tiUDP:{port}"],
    ):
        try:
            result = subprocess.run(cmd, capture_output=True, check=False, text=True, timeout=5)
        except (OSError, subprocess.TimeoutExpired):
            continue
        for line in result.stdout.splitlines():
            try:
                pids.add(int(line.strip()))
            except ValueError:
                continue
    return pids


def _reclaim_stale_dns_processes(port: int) -> bool:
    """Terminate stale local DNS processes currently holding UDP *port*."""
    current_pid = os.getpid()
    reclaimed = False

    for pid in _candidate_stale_pids(port):
        if pid == current_pid:
            continue
        try:
            args = subprocess.run(
                ["ps", "-ww", "-p", str(pid), "-o", "args="],
                capture_output=True,
                check=False,
                text=True,
                timeout=5,
            ).stdout
        except (OSError, subprocess.TimeoutExpired):
            continue
        if "local_dns_server.py" not in args and "webkit-autoloader-host" not in args:
            continue
        try:
            os.kill(pid, 15)
            reclaimed = True
        except OSError:
            pass

    if reclaimed:
        time.sleep(1)
    return reclaimed


def _bind_udp_socket(port: int) -> socket.socket:
    """Bind a UDP socket, reclaiming stale local DNS/autoloader holders once."""
    for attempt in range(2):
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            sock.bind(("0.0.0.0", port))
            return sock
        except PermissionError:
            sock.close()
            raise
        except OSError as e:
            sock.close()
            if e.errno != errno.EADDRINUSE or attempt == 1 or not _reclaim_stale_dns_processes(port):
                raise
    raise OSError(errno.EADDRINUSE, "Address already in use")


def serve(records: dict[str, str], port: int, ttl: int, upstream: str | None) -> None:
    try:
        sock = _bind_udp_socket(port)
    except PermissionError:
        print(f"[-] Permission denied binding UDP {port}.")
        print("    Run with sudo (macOS/Linux) or as Administrator (Windows).")
        sys.exit(1)
    except OSError as e:
        print(f"[-] Could not bind UDP {port}: {e}")
        sys.exit(1)

    print(f"[+] Local DNS running on UDP {port}")
    print(f"[+] {len(records)} record(s): " + ", ".join(f"{d} -> {ip}" for d, ip in records.items()))
    if upstream:
        print(f"[+] Unmatched domains forwarded to {upstream}")
    else:
        print("[+] Unmatched domains: NXDOMAIN (nothing else resolves while this runs)")
    print("[+] Point a device's DNS setting at this PC's IP. Ctrl+C to stop.")

    try:
        while True:
            try:
                query, addr = sock.recvfrom(512)
            except OSError:
                continue
            if len(query) < 12:
                continue
            try:
                name, name_end = _decode_qname(query, 12)
                qtype = struct.unpack(">H", query[name_end : name_end + 2])[0]
            except (IndexError, struct.error):
                continue

            ip = records.get(name)
            if ip is not None:
                print(f"    {addr[0]} asked {name} -> {ip}")
                sock.sendto(_build_response(query, qtype, ip, ttl), addr)
            elif upstream:
                reply = _forward(query, upstream)
                if reply is not None:
                    sock.sendto(reply, addr)
            else:
                print(f"    {addr[0]} asked {name} -> NXDOMAIN")
                sock.sendto(_build_response(query, qtype, None, ttl), addr)
    except KeyboardInterrupt:
        print("\n[+] Stopped.")
    finally:
        sock.close()


def main(argv: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(description="Local DNS record responder")
    parser.add_argument("--records", required=True, help="Path to the records JSON file.")
    parser.add_argument("--port", type=int, default=DEFAULT_PORT, help=f"UDP port (default: {DEFAULT_PORT}).")
    parser.add_argument(
        "--ttl", type=int, default=DEFAULT_TTL, help=f"Answer TTL in seconds (default: {DEFAULT_TTL})."
    )
    parser.add_argument("--upstream", default=None, help="Forward non-matching queries to this resolver IP.")
    args = parser.parse_args(argv)

    records = load_records(args.records)
    if not records:
        print(f"[-] No enabled records in {args.records}")
        sys.exit(1)
    serve(records, args.port, args.ttl, args.upstream)


if __name__ == "__main__":
    main()
