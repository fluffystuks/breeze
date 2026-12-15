"""Serve fixed DNS answers for one isolated test zone and log each request."""
import argparse
import ipaddress
import json
import re
import socketserver
import struct
import sys
import threading
from datetime import datetime, timezone


HEADER = struct.Struct("!6H")
QUESTION = struct.Struct("!2H")
RECORD = struct.Struct("!3HIH")
LENGTH = struct.Struct("!H")
RECORDS = {1: ipaddress.IPv4Address("192.0.2.80").packed,
           28: ipaddress.IPv6Address("2001:db8::80").packed}


def answer(packet, zone, transport, peer):
    if len(packet) < HEADER.size:
        return None
    ident, query_flags, questions, _, _, _ = HEADER.unpack_from(packet)
    if questions != 1 or query_flags & 0xF800:
        return None

    labels = []
    offset = HEADER.size
    while offset < len(packet) and offset < HEADER.size + 255:
        size = packet[offset]
        offset += 1
        if size == 0:
            break
        if size > 63 or offset + size >= len(packet):
            return None
        label = packet[offset:offset + size]
        if not re.fullmatch(rb"[A-Za-z0-9_-]+", label):
            return None
        labels.append(label.decode("ascii").lower())
        offset += size
    else:
        return None
    if offset + QUESTION.size > len(packet):
        return None

    name = ".".join(labels)
    qtype, qclass = QUESTION.unpack_from(packet, offset)
    within_zone = qclass == 1 and name.endswith("." + zone)
    data = RECORDS.get(qtype) if within_zone else None
    flags = 0x8000 | (query_flags & 0x0100) | (0x0400 if within_zone else 5)
    dns_status = "NOERROR" if within_zone else "REFUSED"
    print(json.dumps({"utc": datetime.now(timezone.utc).isoformat(), "transport": transport,
                      "client": peer[0], "port": peer[1], "name": name, "qtype": qtype,
                      "status": dns_status, "answers": int(data is not None)}), flush=True)
    response = HEADER.pack(ident, flags, 1, int(data is not None), 0, 0)
    response += packet[HEADER.size:offset + QUESTION.size]
    if data is not None:
        response += RECORD.pack(0xC00C, qtype, 1, 60, len(data)) + data
    return response


class Datagram(socketserver.BaseRequestHandler):
    def handle(self):
        packet, sock = self.request
        response = answer(packet, self.server.zone, "udp", self.client_address)
        if response is not None:
            sock.sendto(response, self.client_address)


class Stream(socketserver.StreamRequestHandler):
    timeout = 5

    def handle(self):
        try:
            while len(prefix := self.rfile.read(LENGTH.size)) == LENGTH.size:
                size, = LENGTH.unpack(prefix)
                packet = self.rfile.read(size)
                if len(packet) != size:
                    return
                response = answer(packet, self.server.zone, "tcp", self.client_address)
                if response is None:
                    return
                self.wfile.write(LENGTH.pack(len(response)) + response)
        except (ConnectionError, TimeoutError):
            return


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bind", type=ipaddress.IPv4Address, required=True)
    parser.add_argument("--port", type=int, default=53)
    parser.add_argument("--zone", required=True)
    args = parser.parse_args()
    zone = args.zone.lower().rstrip(".")
    label = r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?"
    if len(zone) > 200 or not re.fullmatch(rf"{label}(?:\.{label})+", zone):
        parser.error("--zone must be a DNS suffix with at least two labels")
    if args.bind.is_unspecified or args.bind.is_multicast or not 1 <= args.port <= 65535:
        parser.error("specify one unicast IPv4 address and a port from 1 to 65535")
    address = (str(args.bind), args.port)
    with socketserver.UDPServer(address, Datagram) as udp, \
            socketserver.ThreadingTCPServer(address, Stream) as tcp:
        udp.zone = tcp.zone = zone
        tcp.daemon_threads = True
        worker = threading.Thread(target=udp.serve_forever)
        worker.start()
        try:
            print(f"{zone}: UDP/TCP {address[0]}:{address[1]}", flush=True, file=sys.stderr)
            tcp.serve_forever()
        except KeyboardInterrupt:
            pass
        finally:
            udp.shutdown()
            worker.join()


if __name__ == "__main__":
    main()
