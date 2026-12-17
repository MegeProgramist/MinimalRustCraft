#!/usr/bin/env python3
"""M1 smoke test: Java status ping and Bedrock RakNet unconnected ping.

Standard library only. Run from the repository root:
    python3 scripts/smoke_m1.py --java-port 25565 --bedrock-port 19132
"""

import argparse
import json
import socket
import struct
import sys

JAVA_PROTOCOL = 777
JAVA_VERSION = "26.3"
BEDROCK_PROTOCOL = 2259
BEDROCK_VERSION = "1.26.70"
RAKNET_MAGIC = bytes.fromhex("00ffff00fefefefefdfdfdfd12345678")


def encode_varint(value: int) -> bytes:
    value &= 0xFFFFFFFF
    out = bytearray()
    while True:
        byte = value & 0x7F
        value >>= 7
        if value:
            out.append(byte | 0x80)
        else:
            out.append(byte)
            return bytes(out)


def encode_string(text: str) -> bytes:
    raw = text.encode("utf-8")
    return encode_varint(len(raw)) + raw


class Reader:
    def __init__(self, data: bytes):
        self.data = data
        self.pos = 0

    def read(self, n: int) -> bytes:
        end = self.pos + n
        if end > len(self.data):
            raise EOFError("truncated packet")
        chunk = self.data[self.pos:end]
        self.pos = end
        return chunk

    def varint(self) -> int:
        result = 0
        for shift in range(0, 35, 7):
            (byte,) = self.read(1)
            result |= (byte & 0x7F) << shift
            if not byte & 0x80:
                if result & 0x80000000:
                    result -= 0x100000000
                return result
        raise ValueError("VarInt too long")

    def string(self) -> str:
        length = self.varint()
        if length < 0:
            raise ValueError("negative string length")
        return self.read(length).decode("utf-8")


def recv_exact(sock: socket.socket, n: int) -> bytes:
    chunks = []
    remaining = n
    while remaining:
        chunk = sock.recv(remaining)
        if not chunk:
            raise EOFError("connection closed")
        chunks.append(chunk)
        remaining -= len(chunk)
    return b"".join(chunks)


def read_varint_socket(sock: socket.socket) -> int:
    result = 0
    for shift in range(0, 35, 7):
        (byte,) = recv_exact(sock, 1)
        result |= (byte & 0x7F) << shift
        if not byte & 0x80:
            if result & 0x80000000:
                result -= 0x100000000
            return result
    raise ValueError("VarInt too long")


def send_packet(sock: socket.socket, payload: bytes) -> None:
    sock.sendall(encode_varint(len(payload)) + payload)


def recv_frame(sock: socket.socket) -> bytes:
    length = read_varint_socket(sock)
    if length <= 0:
        raise ValueError(f"bad frame length {length}")
    return recv_exact(sock, length)


def packet(packet_id: int, payload: bytes = b"") -> bytes:
    return encode_varint(packet_id) + payload


def handshake(protocol: int, host: str, port: int, intent: int) -> bytes:
    return packet(
        0,
        encode_varint(protocol)
        + encode_string(host)
        + struct.pack(">H", port)
        + encode_varint(intent),
    )


def test_java(args: argparse.Namespace) -> None:
    host, port = args.java_host, args.java_port

    with socket.create_connection((host, port), timeout=5) as sock:
        send_packet(sock, handshake(JAVA_PROTOCOL, "localhost", port, 1))
        send_packet(sock, packet(0))  # status_request
        frame = recv_frame(sock)
        reader = Reader(frame)
        assert reader.varint() == 0, "expected status_response"
        raw_json = reader.string()
        assert reader.pos == len(frame), "trailing bytes in status response"
        status = json.loads(raw_json)
        assert status["version"] == {"name": JAVA_VERSION, "protocol": JAVA_PROTOCOL}, status
        assert status["players"]["max"] >= 1, status
        assert "description" in status, status

        timestamp = 1234567890
        send_packet(sock, packet(1, struct.pack(">q", timestamp)))
        frame = recv_frame(sock)
        reader = Reader(frame)
        assert reader.varint() == 1, "expected pong_response"
        assert struct.unpack(">q", reader.read(8))[0] == timestamp
        assert reader.pos == len(frame)
    print(f"java status: ok (protocol {JAVA_PROTOCOL}, {JAVA_VERSION})")

    # A login handshake with an unsupported protocol version receives a
    # structured login-state disconnect, not a silent close.
    with socket.create_connection((host, port), timeout=5) as sock:
        send_packet(sock, handshake(JAVA_PROTOCOL - 1, "localhost", port, 2))
        frame = recv_frame(sock)
        reader = Reader(frame)
        assert reader.varint() == 0, "expected login_disconnect"
        reason = json.loads(reader.string())
        assert "text" in reason, reason
        assert "Incompatible" in reason["text"], reason
    print("java incompatible protocol rejection: ok (structured disconnect)")


def test_bedrock(args: argparse.Namespace) -> None:
    host, port = args.bedrock_host, args.bedrock_port
    ping_time = 0x0102030405060708
    client_guid = 0x1112131415161718
    request = b"\x01" + struct.pack(">Q", ping_time) + RAKNET_MAGIC + struct.pack(">Q", client_guid)

    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        sock.settimeout(5)
        sock.sendto(request, (host, port))
        pong, _ = sock.recvfrom(4096)

    assert len(pong) > 35, f"short pong ({len(pong)} bytes)"
    assert pong[0] == 0x1C, f"unexpected packet id {pong[0]:#x}"
    (returned_time,) = struct.unpack(">Q", pong[1:9])
    (server_guid,) = struct.unpack(">Q", pong[9:17])
    assert returned_time == ping_time, "pong did not echo ping time"
    assert server_guid != 0, "pong has zero server GUID"
    assert pong[17:33] == RAKNET_MAGIC, "invalid RakNet magic in pong"
    (motd_len,) = struct.unpack(">H", pong[33:35])
    assert motd_len == len(pong) - 35, "MOTD length mismatch"
    motd = pong[35:].decode("utf-8")
    fields = motd.split(";")
    assert len(fields) >= 12, f"too few MOTD fields: {fields}"
    assert fields[0] == "MCPE", fields
    assert fields[2] == str(BEDROCK_PROTOCOL), fields
    assert fields[3] == BEDROCK_VERSION, fields
    assert int(fields[6]) == server_guid, "MOTD server id differs from pong GUID"
    print(f"bedrock ping: ok (protocol {BEDROCK_PROTOCOL}, {BEDROCK_VERSION})")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--java-host", default="127.0.0.1")
    parser.add_argument("--java-port", type=int, default=25565)
    parser.add_argument("--bedrock-host", default="127.0.0.1")
    parser.add_argument("--bedrock-port", type=int, default=19132)
    parser.add_argument("--skip-bedrock", action="store_true",
                        help="skip RakNet ping (when the built-in Bedrock listener is disabled / Geyser owns 19132)")
    args = parser.parse_args()

    try:
        test_java(args)
        if args.skip_bedrock:
            print("bedrock ping: skipped (--skip-bedrock)")
        else:
            test_bedrock(args)
    except Exception as error:  # noqa: BLE001 - smoke script prints any failure
        print(f"smoke test failed: {type(error).__name__}: {error}", file=sys.stderr)
        return 1
    print("M1 smoke test passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
