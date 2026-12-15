"""Measure STUN and HTTP/3 through a SOCKS5 UDP association with TUN disabled."""
from contextlib import contextmanager
import ipaddress
import os
import selectors
import socket
import struct
import subprocess
from urllib.parse import urlsplit


@contextmanager
def udp_association(port, address, destination_port):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as data, \
            socket.create_connection(("127.0.0.1", port), timeout=3) as control, \
            control.makefile("rb") as stream:
        data.bind(("127.0.0.1", 0))
        data.settimeout(4)
        control.sendall(b"\x05\x01\x00")
        if stream.read(2) != b"\x05\x00":
            raise ValueError("SOCKS negotiation failed")
        control.sendall(b"\x05\x03\x00\x01\x7f\x00\x00\x01"
                        + struct.pack("!H", data.getsockname()[1]))
        reply = stream.read(10)
        if len(reply) != 10 or reply[:4] != b"\x05\x00\x00\x01" or reply[4:8] not in (
            b"\x00\x00\x00\x00", b"\x7f\x00\x00\x01"
        ):
            raise ValueError("SOCKS UDP ASSOCIATE failed")
        data.connect(("127.0.0.1", int.from_bytes(reply[8:], "big")))
        header = b"\x00\x00\x00\x01" + socket.inet_aton(address) + struct.pack("!H", destination_port)
        yield data, header


def socks_stun(port, host, mapped_ip):
    token = bytes.fromhex("2112a442") + os.urandom(12)
    with udp_association(port, socket.gethostbyname(host), 19302) as (data, header):
        data.send(header + b"\x00\x01\x00\x00" + token)
        packet = data.recv(2048)
        return mapped_ip(packet[len(header):], token) if packet.startswith(header) else None


def socks_quic(port, curl, url, address_parser):
    host = urlsplit(url).hostname
    with udp_association(port, socket.gethostbyname(host), 443) as (data, header), \
            socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as relay, selectors.DefaultSelector() as selector:
        relay.bind(("127.0.0.1", 0))
        selector.register(relay, selectors.EVENT_READ)
        selector.register(data, selectors.EVENT_READ)
        cmd = [curl, "-q", "-4", "--noproxy", "*", "--proxy", "", "--http3-only",
               "--connect-to", f"{host}:443:127.0.0.1:{relay.getsockname()[1]}",
               "--max-time", "8", "--max-filesize", "4096", "--silent", "--show-error",
               "--fail", "--write-out", "\n%{http_version}", url]
        with subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) as request:
            peer = None
            try:
                while request.poll() is None:
                    for key, _ in selector.select(0.1):
                        if key.fileobj == relay:
                            payload, peer = relay.recvfrom(65535)
                            data.send(header + payload)
                        else:
                            packet = data.recv(65535)
                            if peer and packet.startswith(header):
                                relay.sendto(packet[len(header):], peer)
                body, error = request.communicate()
            finally:
                if request.poll() is None:
                    request.kill()
            payload, _, version = body.rpartition("\n")
            observed = address_parser(url, payload)
            return {"curl": request.returncode, "http_version": version, "error": error.strip(),
                    "exit": observed if observed and ipaddress.ip_address(observed).version == 4 else None}
