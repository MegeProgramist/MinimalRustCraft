#!/usr/bin/env python3
"""M2 smoke test: Java offline login, configuration, flat world, movement and chat.

Standard library only. Run against a server using the default survival flat
world configuration:
    python3 scripts/smoke_m2.py --port 25565 --view-distance 8
"""

import argparse
import hashlib
import json
import socket
import struct
import sys
import time
import uuid

JAVA_PROTOCOL = 777
JAVA_VERSION = "26.3"
INGAME_BLOCK_STATES = {0, 1, 9, 10, 14, 15, 88, 89, 121, 127, 140, 143, 146, 294, 322, 350, 677, 8598}
MOB_ENTITY_TYPES = {
    26: (4, (1063, 1262)),  # chicken: feather, raw chicken
    30: (10, (1260, 1133)),  # cow: beef, leather
    101: (10, (1097,)),  # pig: porkchop
    114: (8, (250,)),  # sheep: white wool
    154: (20, (1264,)),  # zombie: rotten flesh
}
ZOMBIE_ENTITY_TYPE = 154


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


def packet(packet_id: int, payload: bytes = b"") -> bytes:
    return encode_varint(packet_id) + payload


def pack_block_pos(x: int, y: int, z: int) -> int:
    value = ((x & 0x3FFFFFF) << 38) | ((z & 0x3FFFFFF) << 12) | (y & 0xFFF)
    if value >= 1 << 63:
        value -= 1 << 64
    return value


def read_slot(reader: Reader):
    count = reader.varint()
    if count <= 0:
        return None
    item_id = reader.varint()
    added = reader.varint()
    assert added == 0, f"unexpected added components {added}"
    removed = reader.varint()
    assert removed == 0, f"unexpected removed components {removed}"
    return (item_id, count)


def unpack_block_pos(packed: int) -> tuple:
    x = (packed >> 38) & 0x3FFFFFF
    if x >= 0x2000000:
        x -= 0x4000000
    y = packed & 0xFFF
    if y >= 0x800:
        y -= 0x1000
    z = (packed >> 12) & 0x3FFFFFF
    if z >= 0x2000000:
        z -= 0x4000000
    return x, y, z


def offline_uuid(name: str) -> uuid.UUID:
    digest = bytearray(hashlib.md5(("OfflinePlayer:" + name).encode()).digest())
    digest[6] = (digest[6] & 0x0F) | 0x30
    digest[8] = (digest[8] & 0x3F) | 0x80
    return uuid.UUID(bytes=bytes(digest))


class Reader:
    def __init__(self, data: bytes):
        self.data = data
        self.pos = 0

    def remaining(self) -> int:
        return len(self.data) - self.pos

    def read(self, n: int) -> bytes:
        end = self.pos + n
        if end > len(self.data):
            raise EOFError("truncated packet")
        chunk = self.data[self.pos:end]
        self.pos = end
        return chunk

    def u8(self) -> int:
        return self.read(1)[0]

    def i8(self) -> int:
        return struct.unpack(">b", self.read(1))[0]

    def u16(self) -> int:
        return struct.unpack(">H", self.read(2))[0]

    def i16(self) -> int:
        return struct.unpack(">h", self.read(2))[0]

    def i32(self) -> int:
        return struct.unpack(">i", self.read(4))[0]

    def i64(self) -> int:
        return struct.unpack(">q", self.read(8))[0]

    def f32(self) -> float:
        return struct.unpack(">f", self.read(4))[0]

    def f64(self) -> float:
        return struct.unpack(">d", self.read(8))[0]

    def varint(self) -> int:
        result = 0
        for shift in range(0, 35, 7):
            byte = self.u8()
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

    def byte_array(self) -> bytes:
        return self.read(self.varint())

    def uuid(self) -> uuid.UUID:
        return uuid.UUID(bytes=self.read(16))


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


def read_varint_sock(sock: socket.socket) -> int:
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
    length = read_varint_sock(sock)
    if length <= 0:
        raise ValueError(f"bad frame length {length}")
    return recv_exact(sock, length)


def handshake(protocol: int, host: str, port: int, intent: int) -> bytes:
    return packet(
        0,
        encode_varint(protocol)
        + encode_string(host)
        + struct.pack(">H", port)
        + encode_varint(intent),
    )


def read_nbt_text(reader: Reader) -> str:
    tag = reader.u8()
    if tag == 8:  # TAG_String
        length = reader.u16()
        return reader.read(length).decode("utf-8")
    if tag == 10:  # TAG_Compound: only need "text" for our tests
        while True:
            inner = reader.u8()
            if inner == 0:
                return ""
            name_len = reader.u16()
            name = reader.read(name_len).decode("utf-8")
            if inner == 8:
                value = reader.read(reader.u16()).decode("utf-8")
                if name == "text":
                    return value
            else:
                raise AssertionError(f"unsupported NBT text tag {inner} ({name})")
    raise AssertionError(f"unexpected text component tag {tag}")


class JavaClient:
    """Minimal 777 client with the same login/configuration flow as vanilla."""

    def __init__(self, host: str, port: int, name: str, timeout: float = 10.0):
        self.name = name
        self.sock = socket.create_connection((host, port), timeout=timeout)
        self.sock.settimeout(timeout)
        self.next_teleport = None
        self.position = None
        self.chunks = []
        self.messages = []
        self.keepalives = []
        self.disconnect = None
        self.view_distance = None
        self.login_play = None
        self.player_info_uuids = []
        self.removed_info_uuids = []
        self.attributes = None
        self.batch_sizes = []
        self.entities = {}
        self.forgotten_chunks = []
        self.chunk_center = None
        self.chunk_batches = 0
        self.commands_declared = False
        self.game_events = []
        self.abilities = []
        self.moved_modes = []
        self.block_updates = []
        self.block_acks = []
        self.entity_data = []
        self.inventory = {}
        self.inventory_content_received = False
        self.inventory_history = []
        self.health = 20.0
        self.food = 20
        self.equipment = {}
        self.damage_events = []
        self.hurt_animations = []
        self.combat_death = None
        self.respawn_count = 0
        self.swings = []

    def close(self) -> None:
        try:
            self.sock.close()
        except OSError:
            pass

    def send(self, packet_id: int, payload: bytes = b"") -> None:
        send_packet(self.sock, packet(packet_id, payload))

    def send_client_information(self) -> None:
        payload = (
            encode_string("en_us")
            + struct.pack(">b", 8)
            + encode_varint(0)
            + b"\x01"
            + bytes([0x7F])
            + encode_varint(1)
            + b"\x00\x00"
            + encode_varint(0)
        )
        self.send(0x00 if self.state == "config" else 0x0E, payload)

    def start_login(self, protocol: int = JAVA_PROTOCOL, login_start: bool = True) -> bytes:
        self.sock.sendall(
            encode_varint(len(handshake(protocol, "localhost", self.sock.getpeername()[1], 2)))
            + handshake(protocol, "localhost", self.sock.getpeername()[1], 2)
        )
        if not login_start:
            return recv_frame(self.sock)
        payload = (
            packet(0)
            + encode_string(self.name)
            + uuid.uuid4().bytes
        )
        send_packet(self.sock, payload)
        return recv_frame(self.sock)

    def configure(self, known_core: bool = True) -> dict:
        """Complete login + configuration, leaving the connection in play."""
        frame = self.start_login()
        reader = Reader(frame)
        packet_id = reader.varint()
        if packet_id == 0:
            return {
                "login_disconnect": json.loads(reader.string()),
            }
        assert packet_id == 2, f"expected login success, got {packet_id:#x}"
        profile_uuid = reader.uuid()
        profile_name = reader.string()
        properties = reader.varint()
        for _ in range(properties):
            _ = reader.string()
            _ = reader.string()
            if reader.read(1) != b"\x00":
                _ = reader.string()
        session_uuid = reader.uuid()
        assert session_uuid != uuid.UUID(int=0)
        self.profile_uuid = profile_uuid
        self.profile_name = profile_name
        assert profile_name == self.name
        assert profile_uuid == offline_uuid(self.name), "offline UUID mismatch"
        # Login Acknowledged
        send_packet(self.sock, packet(3))
        self.state = "config"
        self.send_client_information()

        info = {
            "feature_flags": None,
            "known_packs": None,
            "registries": {},
            "tag_registries": {},
            "tag_total": 0,
            "tag_entries": 0,
        }
        while True:
            frame = recv_frame(self.sock)
            reader = Reader(frame)
            packet_id = reader.varint()
            if packet_id == 0x01:  # custom payload (brand)
                channel = reader.string()
                if channel == "minecraft:brand":
                    brand = Reader(reader.read(reader.remaining()))
                    info["brand"] = brand.string()
            elif packet_id == 0x0D:
                count = reader.varint()
                info["feature_flags"] = [reader.string() for _ in range(count)]
            elif packet_id == 0x0F:
                count = reader.varint()
                packs = [(reader.string(), reader.string(), reader.string()) for _ in range(count)]
                info["known_packs"] = packs
                if known_core:
                    reply = [(ns, pid, ver) for ns, pid, ver in packs
                             if ns == "minecraft" and pid == "core"]
                else:
                    reply = []
                payload = encode_varint(len(reply))
                for ns, pid, ver in reply:
                    payload += encode_string(ns) + encode_string(pid) + encode_string(ver)
                self.send(0x07, payload)
            elif packet_id == 0x07:
                registry = reader.string()
                count = reader.varint()
                entries = []
                for _ in range(count):
                    entries.append(reader.string())
                    assert reader.u8() == 0, "registry data must not contain NBT"
                assert reader.remaining() == 0
                info["registries"][registry] = entries
            elif packet_id == 0x0E:
                registry_count = reader.varint()
                total_tags = 0
                total_entries = 0
                for _ in range(registry_count):
                    registry = reader.string()
                    tag_count = reader.varint()
                    tags = []
                    for _ in range(tag_count):
                        name = reader.string()
                        entries = reader.varint()
                        ids = [reader.varint() for _ in range(entries)]
                        tags.append((name, ids))
                        total_tags += 1
                        total_entries += len(ids)
                    info["tag_registries"][registry] = tags
                assert reader.remaining() == 0
                info["tag_total"] = total_tags
                info["tag_entries"] = total_entries
            elif packet_id == 0x03:
                assert reader.remaining() == 0
                self.send(0x03)  # Acknowledge Finish Configuration
                self.state = "play"
                return info
            elif packet_id == 0x02:
                reason = read_nbt_text(reader)
                raise AssertionError(f"configuration disconnect: {reason}")
            else:
                raise AssertionError(f"unexpected configuration packet {packet_id:#x}")

    def send_chat(self, text: str) -> None:
        payload = (
            encode_string(text)
            + struct.pack(">q", int(time.time() * 1000))
            + struct.pack(">q", 0)
            + b"\x00"
            + encode_varint(0)
            + b"\x00\x00\x00"
            + b"\x00"
        )
        self.send(0x09, payload)

    def send_command(self, command: str) -> None:
        self.send(0x07, encode_string(command))

    def send_set_carried_item(self, slot: int) -> None:
        self.send(0x36, struct.pack(">h", slot))

    def send_use_item_on(
        self,
        hand: int,
        x: int,
        y: int,
        z: int,
        face: int,
        sequence: int,
    ) -> None:
        payload = (
            encode_varint(hand)
            + struct.pack(">q", pack_block_pos(x, y, z))
            + encode_varint(face)
            + struct.pack(">fff", 0.5, 0.5, 0.5)
            + b"\x00\x00"
            + encode_varint(sequence)
        )
        self.send(0x42, payload)

    def send_creative_slot(self, slot: int, item_id=None, count: int = 0) -> None:
        payload = struct.pack(">h", slot)
        if item_id is None:
            payload += encode_varint(0)
        else:
            payload += (
                encode_varint(count)
                + encode_varint(item_id)
                + encode_varint(0)
                + encode_varint(0)
            )
        self.send(0x39, payload)

    def send_attack(self, entity_id: int) -> None:
        self.send(0x01, encode_varint(entity_id))

    def send_punch(self) -> None:
        self.send(0x2E)

    def send_drop(self, all_items: bool = False) -> None:
        self.send(
            0x29,
            encode_varint(4 if all_items else 5)  # Ctrl+Q: drop all, Q: drop one
            + struct.pack(">q", 0)
            + b"\xff"
            + encode_varint(0),
        )

    def send_container_drop(self, slot: int, all_items: bool = False) -> None:
        payload = (
            encode_varint(0)  # window 0: player inventory
            + encode_varint(1)  # state id
            + struct.pack(">h", slot)
            + bytes([1 if all_items else 0])
            + encode_varint(4)  # mode 4: drop key
            + encode_varint(0)  # no client-predicted changed slots
            + b"\x00"  # carried item: has_item = false
        )
        self.send(0x12, payload)

    def send_client_command(self, action: int) -> None:
        self.send(0x0C, encode_varint(action))

    def send_keepalive(self, value: int) -> None:
        self.send(0x1C, struct.pack(">q", value))

    def handle_play_packet(self, frame: bytes) -> None:
        reader = Reader(frame)
        packet_id = reader.varint()
        if packet_id == 0x32:
            eid = reader.i32()
            hardcore = reader.u8()
            dim_count = reader.varint()
            dims = [reader.string() for _ in range(dim_count)]
            max_players = reader.varint()
            view_distance = reader.varint()
            simulation_distance = reader.varint()
            reduced_debug = reader.u8()
            respawn_screen = reader.u8()
            limited_crafting = reader.u8()
            dimension_type = reader.varint()
            dimension_name = reader.string()
            seed = reader.i64()
            gamemode = reader.varint()
            previous_gamemode = reader.varint()
            is_debug = reader.u8()
            is_flat = reader.u8()
            has_death = reader.u8()
            portal_cooldown = reader.varint()
            sea_level = reader.varint()
            online_mode = reader.u8()
            secure_chat = reader.u8()
            assert reader.remaining() == 0
            assert dimension_name == "minecraft:overworld"
            assert dimension_type == 0
            assert is_debug == 0
            assert has_death == 0
            assert online_mode == 0
            assert secure_chat == 0
            assert hardcore == 0
            assert respawn_screen == 1
            assert reduced_debug == 0
            assert limited_crafting == 0
            self.login_play = {
                "entity_id": eid,
                "dimension_type": dimension_type,
                "dimension_name": dimension_name,
                "dimensions": dims,
                "max_players": max_players,
                "view_distance": view_distance,
                "simulation_distance": simulation_distance,
                "seed": seed,
                "gamemode": gamemode,
                "previous_gamemode": previous_gamemode,
                "is_flat": bool(is_flat),
                "sea_level": sea_level,
                "portal_cooldown": portal_cooldown,
            }
            self.view_distance = view_distance
        elif packet_id == 0x49:
            teleport_id = reader.varint()
            x, y, z = reader.f64(), reader.f64(), reader.f64()
            _vx, _vy, _vz = reader.f64(), reader.f64(), reader.f64()
            yaw, pitch = reader.f32(), reader.f32()
            flags = reader.i32()
            assert reader.remaining() == 0
            assert flags == 0
            self.next_teleport = teleport_id
            self.position = (x, y, z, yaw, pitch)
            # Confirm with the resulting position and report movement.
            self.send(
                0x00,
                encode_varint(teleport_id) + struct.pack(">dddff", x, y, z, yaw, pitch),
            )
            self.send(
                0x1F,
                struct.pack(">dddff", x, y, z, yaw, pitch) + b"\x01",
            )
        elif packet_id == 0x2E:
            self.chunks.append(parse_chunk(frame))
        elif packet_id == 0x04:  # block_changed_ack
            sequence = reader.varint()
            assert reader.remaining() == 0
            self.block_acks.append(sequence)
        elif packet_id == 0x08:  # block_update
            x, y, z = unpack_block_pos(reader.i64())
            block_state = reader.varint()
            assert reader.remaining() == 0
            self.block_updates.append((x, y, z, block_state))
        elif packet_id == 0x12:  # set_container_content
            window_id = reader.varint()
            state_id = reader.varint()
            count = reader.varint()
            assert 0 <= count <= 64
            slots = [read_slot(reader) for _ in range(count)]
            carried = read_slot(reader)
            assert carried is None
            assert reader.remaining() == 0
            if window_id == 0:
                self.inventory = {
                    index: item for index, item in enumerate(slots) if item is not None
                }
                self.inventory_content_received = True
        elif packet_id == 0x14:  # set_container_slot
            window_id = reader.varint()
            state_id = reader.varint()
            slot = reader.i16()
            item = read_slot(reader)
            assert reader.remaining() == 0
            if window_id == 0:
                if item is None:
                    self.inventory.pop(slot, None)
                else:
                    self.inventory[slot] = item
                self.inventory_history.append((slot, item))
        elif packet_id == 0x65:  # set_entity_data
            entity_id = reader.varint()
            entries = []
            while True:
                index = reader.u8()
                if index == 0xFF:
                    break
                typ = reader.varint()
                if typ == 7:  # ITEM_STACK slot
                    count = reader.varint()
                    if count <= 0:
                        value = None
                    else:
                        item_id = reader.varint()
                        add_components = reader.varint()
                        for _ in range(add_components):
                            raise AssertionError("unexpected data component")
                        remove_components = reader.varint()
                        for _ in range(remove_components):
                            raise AssertionError("unexpected removed data component")
                        value = (item_id, count)
                else:
                    raise AssertionError(f"unexpected metadata type {typ}")
                entries.append((index, typ, value))
            assert reader.remaining() == 0
            self.entity_data.append((entity_id, entries))
        elif packet_id == 0x01:  # add_entity
            entity_id = reader.varint()
            entity_uuid = reader.uuid()
            entity_type = reader.varint()
            x, y, z = reader.f64(), reader.f64(), reader.f64()
            b1 = reader.u8()
            if b1 != 0:
                _b2 = reader.u8()
                _packed = reader.i32()
                if b1 & 0x04:
                    reader.varint()
            pitch = reader.u8()
            yaw = reader.u8()
            head_yaw = reader.u8()
            data = reader.varint()
            assert reader.remaining() == 0
            self.entities[entity_id] = {
                "uuid": entity_uuid,
                "type": entity_type,
                "x": x,
                "y": y,
                "z": z,
                "yaw": yaw * 360.0 / 256.0,
                "pitch": pitch * 360.0 / 256.0,
                "head_yaw": head_yaw,
                "data": data,
            }
        elif packet_id == 0x23:  # entity_position_sync
            entity_id = reader.varint()
            path_type = reader.varint()
            assert path_type == 0, f"unexpected entity path type {path_type}"
            x, y, z = reader.f64(), reader.f64(), reader.f64()
            yaw, pitch = reader.f32(), reader.f32()
            on_ground = reader.u8()
            assert reader.remaining() == 0
            if entity_id in self.entities:
                entity = self.entities[entity_id]
                entity["x"], entity["y"], entity["z"] = x, y, z
                entity["yaw"], entity["pitch"] = yaw, pitch
                entity["on_ground"] = bool(on_ground)
        elif packet_id == 0x55:  # rotate_head
            entity_id = reader.varint()
            head_yaw = reader.u8()
            assert reader.remaining() == 0
            if entity_id in self.entities:
                self.entities[entity_id]["head_yaw"] = head_yaw
        elif packet_id == 0x4E:  # remove_entities
            count = reader.varint()
            for _ in range(count):
                self.entities.pop(reader.varint(), None)
            assert reader.remaining() == 0
        elif packet_id == 0x46:  # player_info_remove
            count = reader.varint()
            for _ in range(count):
                removed = reader.uuid()
                self.removed_info_uuids.append(removed)
                if removed in self.player_info_uuids:
                    self.player_info_uuids.remove(removed)
            assert reader.remaining() == 0
        elif packet_id == 0x26:  # forget_level_chunk (Z then X)
            chunk_z = reader.i32()
            chunk_x = reader.i32()
            assert reader.remaining() == 0
            self.forgotten_chunks.append((chunk_x, chunk_z))
        elif packet_id == 0x60:  # set_chunk_cache_center
            cx, cz = reader.varint(), reader.varint()
            assert reader.remaining() == 0
            self.chunk_center = (cx, cz)
        elif packet_id == 0x10:  # declare commands
            nodes = reader.varint()
            self.commands_declared = nodes >= 2
        elif packet_id == 0x27:  # game event
            event = reader.u8()
            value = reader.f32()
            assert reader.remaining() == 0
            self.game_events.append((event, value))
        elif packet_id == 0x41:  # player abilities
            flags = reader.i8()
            flying_speed = reader.f32()
            fov = reader.f32()
            assert reader.remaining() == 0
            self.abilities.append((flags, flying_speed, fov))
        elif packet_id == 0x6A:  # set_health
            self.health = reader.f32()
            self.food = reader.varint()
            _saturation = reader.f32()
            assert reader.remaining() == 0
        elif packet_id == 0x19:  # damage_event
            entity_id = reader.varint()
            source_type = reader.varint()
            source_cause = reader.varint()
            source_direct = reader.varint()
            if reader.u8():
                reader.f64(), reader.f64(), reader.f64()
            assert reader.remaining() == 0
            self.damage_events.append(
                (entity_id, source_type, source_cause, source_direct)
            )
        elif packet_id == 0x2B:  # hurt_animation
            entity_id = reader.varint()
            _yaw = reader.f32()
            assert reader.remaining() == 0
            self.hurt_animations.append(entity_id)
        elif packet_id == 0x45:  # combat_death
            player_id = reader.varint()
            message = read_nbt_text(reader)
            assert reader.remaining() == 0
            self.combat_death = (player_id, message)
        elif packet_id == 0x54:  # respawn
            _dimension_type = reader.varint()
            _dimension_name = reader.string()
            _hashed_seed = reader.i64()
            _game_mode = reader.varint()
            _previous_game_mode = reader.varint()
            _is_debug = reader.u8()
            _is_flat = reader.u8()
            has_death = reader.u8()
            assert not has_death
            _portal_cooldown = reader.varint()
            _sea_level = reader.varint()
            _data_kept = reader.u8()
            assert reader.remaining() == 0
            self.respawn_count += 1
        elif packet_id == 0x68:  # set_equipment
            entity_id = reader.varint()
            while True:
                slot_byte = reader.u8()
                slot = slot_byte & 0x7F
                item = read_slot(reader)
                self.equipment[(entity_id, slot)] = item
                if not (slot_byte & 0x80):
                    break
            assert reader.remaining() == 0
        elif packet_id == 0x7B:  # swing_animation
            entity_id = reader.varint()
            _hand = reader.varint()
            _animation_type = reader.varint()
            _duration = reader.varint()
            assert reader.remaining() == 0
            self.swings.append(entity_id)
        elif packet_id == 0x2D:
            value = reader.i64()
            self.keepalives.append(value)
            self.send_keepalive(value)
        elif packet_id == 0x47:
            mask = reader.u8()
            count = reader.varint()
            for _ in range(count):
                entry_uuid = reader.uuid()
                if entry_uuid not in self.player_info_uuids:
                    self.player_info_uuids.append(entry_uuid)
                if mask & 0x01:
                    reader.string()
                    props = reader.varint()
                    for _ in range(props):
                        reader.string()
                        reader.string()
                        if reader.u8():
                            reader.string()
                if mask & 0x02:
                    if reader.u8():
                        reader.read(16)
                        reader.i64()
                        reader.byte_array()
                        reader.byte_array()
                if mask & 0x04:
                    reader.varint()
                if mask & 0x08:
                    reader.u8()
                if mask & 0x10:
                    reader.varint()
                if mask & 0x20:
                    if reader.u8():
                        raise AssertionError("unexpected display name")
                if mask & 0x40:
                    reader.varint()
                if mask & 0x80:
                    reader.u8()
            assert reader.remaining() == 0
        elif packet_id == 0x86:
            entity_id = reader.varint()
            count = reader.varint()
            attrs = []
            for _ in range(count):
                attr_id = reader.varint()
                value = reader.f64()
                modifiers = []
                for _ in range(reader.varint()):
                    mod_id = reader.string()
                    amount = reader.f64()
                    operation = reader.varint()
                    modifiers.append((mod_id, amount, operation))
                attrs.append((attr_id, value, modifiers))
            assert reader.remaining() == 0
            self.attributes = (entity_id, attrs)
        elif packet_id == 0x7C:
            text = read_nbt_text(reader)
            overlay = reader.u8()
            assert reader.remaining() == 0
            if not overlay:
                self.messages.append(text)
        elif packet_id == 0x0C:
            self.send(0x0B, struct.pack(">f", 16.0))
        elif packet_id == 0x0B:
            self.chunk_batches += 1
            self.batch_sizes.append(reader.varint())
        elif packet_id == 0x20:
            reason = read_nbt_text(reader)
            self.disconnect = reason
        # Other packets are accepted and ignored by this probe client.

    def pump(self, until=None, timeout: float = 5.0) -> None:
        deadline = time.time() + timeout
        while time.time() < deadline:
            if until is not None and until():
                return
            self.sock.settimeout(max(0.05, min(0.5, deadline - time.time())))
            try:
                frame = recv_frame(self.sock)
            except socket.timeout:
                continue
            self.handle_play_packet(frame)
        if until is not None and not until():
            raise AssertionError("timed out waiting for expected server packets")

    def tick_for(self, duration: float) -> None:
        deadline = time.time() + duration
        next_tick = 0.0
        while time.time() < deadline:
            now = time.time()
            if now >= next_tick:
                self.send(0x0D)
                next_tick = now + 0.05
            self.sock.settimeout(0.05)
            try:
                frame = recv_frame(self.sock)
            except socket.timeout:
                continue
            self.handle_play_packet(frame)


def parse_paletted_container(reader: Reader, entries: int) -> dict:
    bpe = reader.u8()
    palette = None
    if bpe == 0:
        palette = [reader.varint()]
        return {"bpe": 0, "palette": palette, "data": []}
    if bpe <= 8:
        count = reader.varint()
        palette = [reader.varint() for _ in range(count)]
    per_long = 64 // bpe
    long_count = (entries + per_long - 1) // per_long
    data = [struct.unpack(">Q", reader.read(8))[0] for _ in range(long_count)]
    return {"bpe": bpe, "palette": palette, "data": data}


def paletted_get(container: dict, index: int) -> int:
    bpe = container["bpe"]
    if bpe == 0:
        return container["palette"][0]
    per_long = 64 // bpe
    long_value = container["data"][index // per_long]
    shift = (index % per_long) * bpe
    value = (long_value >> shift) & ((1 << bpe) - 1)
    if bpe <= 8:
        return container["palette"][value]
    return value


def parse_chunk(frame: bytes) -> dict:
    reader = Reader(frame)
    packet_id = reader.varint()
    assert packet_id == 0x2E
    x, z = reader.i32(), reader.i32()
    heightmap_count = reader.varint()
    heightmaps = {}
    for _ in range(heightmap_count):
        kind = reader.varint()
        longs = [reader.i64() for _ in range(reader.varint())]
        heightmaps[kind] = longs
    data = reader.byte_array()
    block_entities = reader.varint()
    assert block_entities == 0
    sky_mask = reader.byte_array()
    block_mask = reader.byte_array()
    empty_sky_mask = reader.byte_array()
    empty_block_mask = reader.byte_array()
    sky_arrays = [reader.byte_array() for _ in range(reader.varint())]
    block_arrays = [reader.byte_array() for _ in range(reader.varint())]
    assert reader.remaining() == 0

    data_reader = Reader(data)
    sections = []
    for _ in range(24):
        block_count = data_reader.i16()
        fluid_count = data_reader.i16()
        blocks = parse_paletted_container(data_reader, 4096)
        biome = parse_paletted_container(data_reader, 64)
        sections.append(
            {
                "block_count": block_count,
                "fluid_count": fluid_count,
                "blocks": blocks,
                "biome": biome,
            }
        )
    assert data_reader.remaining() == 0
    return {
        "x": x,
        "z": z,
        "heightmaps": heightmaps,
        "data_size": len(data),
        "sections": sections,
        "sky_mask": sky_mask,
        "block_mask": block_mask,
        "empty_sky_mask": empty_sky_mask,
        "empty_block_mask": empty_block_mask,
        "sky_arrays": sky_arrays,
        "block_arrays": block_arrays,
    }


def chunk_block_at(chunk: dict, wx: int, y: int, wz: int) -> int:
    lx = wx - chunk["x"] * 16
    lz = wz - chunk["z"] * 16
    assert 0 <= lx < 16 and 0 <= lz < 16
    rel = y + 64
    assert 0 <= rel < 384
    section = chunk["sections"][rel // 16]
    index = lx + lz * 16 + (rel % 16) * 256
    return paletted_get(section["blocks"], index)


def check_generated_chunk(chunk: dict) -> None:
    assert set(chunk["heightmaps"].keys()) == {1, 4, 5}
    for longs in chunk["heightmaps"].values():
        assert len(longs) == 37, len(longs)
        # First 7 packed 9-bit entries in the first long must be in range.
        value = longs[0] & 0x1FF
        assert 1 <= value <= 385, value
    assert len(chunk["sections"]) == 24
    non_air_total = 0
    for section in chunk["sections"]:
        assert 0 <= section["block_count"] <= 4096
        assert 0 <= section["fluid_count"] <= 4096
        assert section["block_count"] >= section["fluid_count"]
        non_air_total += section["block_count"]
        assert section["blocks"]["bpe"] in (0, 4, 5, 6, 7, 8, 15)
        assert section["biome"]["bpe"] == 0
        assert 0 <= section["biome"]["palette"][0] < 67
    assert 1000 < non_air_total < 24 * 4096
    assert chunk["block_mask"] == b""
    assert chunk["block_arrays"] == []
    assert all(len(array) == 2048 for array in chunk["sky_arrays"])
    assert 1 <= len(chunk["empty_block_mask"]) <= 4


def set_gamemode(client: JavaClient, mode: str) -> None:
    label = mode.capitalize()
    before = len(client.messages)
    client.send_command(f"gamemode {mode}")
    client.pump(
        until=lambda: any(
            message == f"Set own game mode to {label} Mode"
            or message == f"You are already in {label} Mode"
            for message in client.messages[before:]
        ),
        timeout=3.0,
    )


def status_online(host: str, port: int) -> int:
    with socket.create_connection((host, port), timeout=5) as sock:
        sock.sendall(encode_varint(len(handshake(JAVA_PROTOCOL, "localhost", port, 1)))
                     + handshake(JAVA_PROTOCOL, "localhost", port, 1))
        send_packet(sock, packet(0))
        frame = recv_frame(sock)
        reader = Reader(frame)
        assert reader.varint() == 0
        status = json.loads(reader.string())
        return status["players"]["online"]


def test_full_join(args: argparse.Namespace) -> None:
    host, port = args.host, args.port
    alice = JavaClient(host, port, "Alice")
    bob = JavaClient(host, port, "Bob")
    try:
        info_a = alice.configure()
        info_b = bob.configure()
        assert info_a["brand"] == "Rust core"
        assert info_a["feature_flags"] == ["minecraft:vanilla"]
        assert info_a["known_packs"] == [("minecraft", "core", "26.3")]
        assert len(info_a["registries"]) == 32
        total_entries = sum(len(v) for v in info_a["registries"].values())
        assert total_entries == 432, total_entries
        biomes = info_a["registries"]["minecraft:worldgen/biome"]
        assert biomes.index("minecraft:plains") == 41
        assert info_a["registries"]["minecraft:dimension_type"][0] == "minecraft:overworld"
        assert len(info_a["tag_registries"]) == 15
        assert info_a["tag_total"] == 773
        assert info_a["tag_entries"] == 19662
        for required in ("minecraft:block", "minecraft:item", "minecraft:damage_type"):
            assert required in info_a["tag_registries"], required
        assert info_a == info_b
        print("java configuration: ok (32 registries, 432 entries, 773 tags)")

        # Play login sequence and chunks.
        expected_chunks = (2 * args.view_distance + 1) ** 2
        ready = lambda c: (  # noqa: E731
            c.login_play is not None
            and c.next_teleport is not None
            and len(c.chunks) >= expected_chunks
            and bool(c.batch_sizes)
        )
        alice.pump(until=lambda: ready(alice), timeout=10.0)
        bob.pump(until=lambda: ready(bob), timeout=10.0)
        assert alice.login_play["view_distance"] == args.view_distance
        assert alice.login_play["dimension_name"] == "minecraft:overworld"
        assert alice.login_play["gamemode"] == 0
        assert alice.login_play["is_flat"] is False
        assert alice.login_play["dimensions"][0] == "minecraft:overworld"
        assert alice.profile_uuid in alice.player_info_uuids
        assert alice.inventory_content_received
        assert bob.inventory_content_received
        assert alice.attributes is not None
        entity_id, attrs = alice.attributes
        assert entity_id == alice.login_play["entity_id"]
        assert [a[0] for a in attrs] == [26, 13, 8], attrs
        assert abs(attrs[0][1] - 0.1) < 1e-9
        spawn_x, spawn_y, spawn_z, spawn_yaw, spawn_pitch = alice.position
        assert spawn_yaw == 0.0 and spawn_pitch == 0.0
        assert spawn_y == int(spawn_y), "spawn feet should be on a block top"
        assert len(alice.chunks) == expected_chunks
        spawn_chunk = (int(spawn_x // 16), int(spawn_z // 16))
        assert alice.chunk_center == spawn_chunk
        coords = {(c["x"], c["z"]) for c in alice.chunks}
        assert coords == {
            (spawn_chunk[0] + dx, spawn_chunk[1] + dz)
            for dx in range(-args.view_distance, args.view_distance + 1)
            for dz in range(-args.view_distance, args.view_distance + 1)
        }
        spawn_chunk_data = next(
            c for c in alice.chunks if (c["x"], c["z"]) == spawn_chunk
        )
        check_generated_chunk(spawn_chunk_data)
        for chunk in alice.chunks[:5]:
            check_generated_chunk(chunk)
        sx, sy, sz = int(spawn_x // 1), int(spawn_y), int(spawn_z // 1)
        feet_block = chunk_block_at(spawn_chunk_data, sx, sy, sz)
        assert feet_block == 0, f"spawn feet block should be air, got {feet_block}"
        ground_block = chunk_block_at(spawn_chunk_data, sx, sy - 1, sz)
        assert ground_block in INGAME_BLOCK_STATES and ground_block != 0, ground_block
        assert alice.batch_sizes and alice.batch_sizes[0] == expected_chunks
        print(
            f"java play join: ok ({expected_chunks} generated chunks, "
            f"spawn=({spawn_x}, {spawn_y}, {spawn_z}))"
        )

        # Keep Bob creative outside combat/placement windows so wandering
        # zombies do not interfere with unrelated assertions.
        set_gamemode(bob, "creative")

        # ----- Multiplayer visibility: each player sees the other entity -----
        alice_eid = alice.login_play["entity_id"]
        bob_eid = bob.login_play["entity_id"]
        deadline = time.time() + 5
        while time.time() < deadline:
            alice.pump(timeout=0.05)
            bob.pump(timeout=0.05)
            if (
                bob.profile_uuid in alice.player_info_uuids
                and alice.profile_uuid in bob.player_info_uuids
                and bob_eid in alice.entities
                and alice_eid in bob.entities
            ):
                break
        assert bob.profile_uuid in alice.player_info_uuids
        assert alice.profile_uuid in bob.player_info_uuids
        seen_bob = alice.entities[bob_eid]
        seen_alice = bob.entities[alice_eid]
        assert seen_bob["uuid"] == bob.profile_uuid and seen_bob["type"] == 159
        assert seen_alice["uuid"] == alice.profile_uuid and seen_alice["type"] == 159
        assert abs(seen_bob["x"] - bob.position[0]) < 1e-6
        assert abs(seen_bob["y"] - bob.position[1]) < 1e-6
        assert abs(seen_bob["z"] - bob.position[2]) < 1e-6
        # ----- /gamemode command tree and runtime switching -----
        assert alice.commands_declared, "server must declare the /gamemode command tree"
        alice.send_command("gamemode creative")
        alice.pump(
            until=lambda: any(e == (3, 1.0) for e in alice.game_events)
            and any(flags == 0x0D for flags, _, _ in alice.abilities)
            and any("Creative" in m for m in alice.messages),
            timeout=3.0,
        )
        assert alice.abilities[-1][0] == 0x0D
        alice.send_command("gamemode spectator")
        alice.pump(
            until=lambda: any(e == (3, 3.0) for e in alice.game_events)
            and any(flags == 0x07 for flags, _, _ in alice.abilities)
            and any("Spectator" in m for m in alice.messages),
            timeout=3.0,
        )
        assert alice.abilities[-1][0] == 0x07
        alice.send_command("gamemode survival")
        alice.pump(
            until=lambda: any(e == (3, 0.0) for e in alice.game_events)
            and any(flags == 0x00 for flags, _, _ in alice.abilities)
            and any("Survival" in m for m in alice.messages),
            timeout=3.0,
        )
        # Bad gamemode argument gives usage, not a crash.
        alice.send_command("gamemode nope")
        alice.pump(until=lambda: any("Usage: /gamemode" in m for m in alice.messages))
        print("java /gamemode command: ok (creative, spectator, survival)")

        print("java multiplayer visibility: ok (both players see each other)")

        # ----- Block breaking: block update + dropped item visible to all -----
        break_x, break_y, break_z = sx, sy - 1, sz
        assert chunk_block_at(spawn_chunk_data, break_x, break_y, break_z) != 0
        alice.send(
            0x29,
            encode_varint(3)  # stop destroy block (survival)
            + struct.pack(">q", pack_block_pos(break_x, break_y, break_z))
            + bytes([1])  # face +Y
            + encode_varint(7),  # block change sequence
        )
        block_event = (break_x, break_y, break_z, 0)
        item_entities = lambda c: [  # noqa: E731
            eid for eid, ent in c.entities.items() if ent["type"] == 72
        ]
        item_meta = lambda c, eid: [  # noqa: E731
            entries for target, entries in c.entity_data if target == eid
        ]
        for client in (alice, bob):
            client.pump(
                until=lambda c=client: block_event in c.block_updates
                and bool(item_entities(c))
                and any(
                    entries
                    and entries[0][0] == 8
                    and entries[0][1] == 7
                    and entries[0][2] is not None
                    for eid in item_entities(c)
                    for entries in item_meta(c, eid)
                ),
                timeout=3.0,
            )
        assert 7 in alice.block_acks
        alice_item = alice.entities[item_entities(alice)[0]]
        bob_item = bob.entities[item_entities(bob)[0]]
        assert bob_item["type"] == 72 and alice_item["type"] == 72
        assert abs(bob_item["x"] - (break_x + 0.5)) < 1e-6
        assert abs(bob_item["y"] - (break_y + 0.25)) < 1e-6
        assert abs(bob_item["z"] - (break_z + 0.5)) < 1e-6
        item_id, item_count = item_meta(alice, item_entities(alice)[0])[0][0][2]
        assert item_id > 0 and item_count == 1
        print("java block breaking: ok (block update and item drop broadcast)")

        set_gamemode(alice, "creative")

        # ----- Pickup: item disappears for everyone and enters inventory -----
        holder = None
        deadline = time.time() + 4
        while time.time() < deadline:
            alice.pump(timeout=0.05)
            bob.pump(timeout=0.05)
            if item_entities(alice) or item_entities(bob):
                continue
            for client in (alice, bob):
                for inv_slot, (inv_item, inv_count) in client.inventory.items():
                    if inv_item == item_id and inv_count >= 1 and 36 <= inv_slot <= 44:
                        holder = client
                        break
                if holder is not None:
                    break
            if holder is not None:
                break
        assert holder is not None, "one player should pick up the dropped item"
        assert not item_entities(alice) and not item_entities(bob)
        assert holder.inventory[36] == (item_id, 1)
        holder_eid = alice_eid if holder is alice else bob_eid
        observer = bob if holder is alice else alice
        observer.pump(
            until=lambda: observer.equipment.get((holder_eid, 0)) == (item_id, 1),
            timeout=3.0,
        )
        print("java item pickup: ok (removed for all players, added to hotbar, hand synced)")

        # ----- Placement: consume item in survival and broadcast block -----
        set_gamemode(alice, "survival")
        set_gamemode(bob, "survival")
        chunks_by_coord = {(c["x"], c["z"]): c for c in alice.chunks}

        def absolute_block_at(wx, wy, wz):
            chunk = chunks_by_coord[(wx // 16, wz // 16)]
            return chunk_block_at(chunk, wx, wy, wz)

        candidates = []
        base_x, base_y, base_z = int(sx), int(sy), int(sz)
        for dx, dz in (
            (1, 0), (-1, 0), (0, 1), (0, -1),
            (1, 1), (-1, -1), (1, -1), (-1, 1),
        ):
            cx, cz = base_x + dx, base_z + dz
            cy = base_y - 1
            clicked_state = absolute_block_at(cx, cy, cz)
            above_state = absolute_block_at(cx, cy + 1, cz)
            if clicked_state in INGAME_BLOCK_STATES and clicked_state != 0 and above_state == 0:
                candidates.append((cx, cy, cz))
        assert candidates, "no suitable block to place against"
        click = candidates[0]
        cx, cy, cz = click
        target = (cx, cy + 1, cz)
        place_states = {
            1: 1, 54: 9, 55: 10, 62: 14, 63: 15, 88: 121, 92: 127,
            163: 140, 164: 143, 165: 146, 215: 294, 216: 322, 217: 350,
            231: 661, 234: 677, 412: 8598,
        }
        expected_state = place_states[item_id]
        holder.send_set_carried_item(0)
        holder.send_use_item_on(0, cx, cy, cz, 1, 11)
        expected_update = (target[0], target[1], target[2], expected_state)
        for client in (alice, bob):
            client.pump(
                until=lambda c=client: expected_update in c.block_updates,
                timeout=3.0,
            )
        holder.pump(until=lambda: 11 in holder.block_acks, timeout=3.0)
        assert 36 not in holder.inventory
        print("java block placement: ok (consumed item, block broadcast to all)")

        set_gamemode(bob, "creative")

        # ----- Creative placement: block from creative slot is not consumed -----
        alice.send_command("gamemode creative")
        alice.pump(
            until=lambda: any(e == (3, 1.0) for e in alice.game_events)
            and any(flags == 0x0D for flags, _, _ in alice.abilities),
            timeout=3.0,
        )
        alice.send_creative_slot(37, item_id=1, count=2)  # stone
        alice.pump(until=lambda: alice.inventory.get(37) == (1, 2), timeout=3.0)
        alice.send_set_carried_item(1)
        bob.pump(
            until=lambda: bob.equipment.get((alice_eid, 0)) == (1, 2),
            timeout=3.0,
        )
        click2 = next(c for c in candidates if c != click)
        cx2, cy2, cz2 = click2
        target2 = (cx2, cy2 + 1, cz2)
        alice.send_use_item_on(0, cx2, cy2, cz2, 1, 12)
        expected2 = (target2[0], target2[1], target2[2], 1)
        for client in (alice, bob):
            client.pump(
                until=lambda c=client: expected2 in c.block_updates,
                timeout=3.0,
            )
        alice.pump(until=lambda: 12 in alice.block_acks, timeout=3.0)
        assert alice.inventory.get(37) == (1, 2)
        print("java creative placement: ok (item kept, equipment synced, block broadcast to all)")

        # ----- Q/Ctrl+Q drop: stack shrinks, entity appears, hand syncs -----
        def has_item_drop(client, expected_item, expected_count):
            return any(
                entries
                and entries[0][0] == 8
                and entries[0][2] == (expected_item, expected_count)
                for eid in item_entities(client)
                for entries in item_meta(client, eid)
            )

        alice.send_drop(all_items=False)
        alice.pump(until=lambda: alice.inventory.get(37) == (1, 1), timeout=3.0)
        bob.pump(
            until=lambda: bob.equipment.get((alice_eid, 0)) == (1, 1),
            timeout=3.0,
        )
        for client in (alice, bob):
            client.pump(
                until=lambda c=client: has_item_drop(c, 1, 1),
                timeout=3.0,
            )
        print("java Q drop: ok (item entity + hand/equipment sync)")

        # ----- Inventory Click Container drop and creative slot -1 drop -----
        alice.send_creative_slot(38, item_id=55, count=5)  # dirt
        alice.pump(until=lambda: alice.inventory.get(38) == (55, 5), timeout=3.0)
        alice.send_container_drop(38, all_items=False)
        alice.pump(until=lambda: alice.inventory.get(38) == (55, 4), timeout=3.0)
        for client in (alice, bob):
            client.pump(
                until=lambda c=client: has_item_drop(c, 55, 1), timeout=3.0
            )
        alice.send_container_drop(38, all_items=True)
        alice.pump(until=lambda: 38 not in alice.inventory, timeout=3.0)
        for client in (alice, bob):
            client.pump(
                until=lambda c=client: has_item_drop(c, 55, 4), timeout=3.0
            )
        alice.send_creative_slot(-1, item_id=1, count=3)
        for client in (alice, bob):
            client.pump(
                until=lambda c=client: has_item_drop(c, 1, 3), timeout=3.0
            )
        assert alice.inventory.get(37) == (1, 1)
        print(
            "java inventory drop: ok (Click Container Q/Ctrl+Q and creative slot -1)"
        )

        # Ctrl+Q through Player Action drops the whole selected stack.
        alice.send_creative_slot(37, item_id=55, count=6)
        alice.pump(until=lambda: alice.inventory.get(37) == (55, 6), timeout=3.0)
        alice.send_drop(all_items=True)
        alice.pump(until=lambda: 37 not in alice.inventory, timeout=3.0)
        bob.pump(
            until=lambda: bob.equipment.get((alice_eid, 0)) is None,
            timeout=3.0,
        )
        for client in (alice, bob):
            client.pump(
                until=lambda c=client: has_item_drop(c, 55, 6),
                timeout=3.0,
            )
        print("java Ctrl+Q drop: ok (whole stack + item entity + hand sync)")

        # ----- PvP: attack, health, death message and respawn -----
        before_events = len(alice.game_events)
        before_abilities = len(alice.abilities)
        alice.send_command("gamemode survival")
        alice.pump(
            until=lambda: len(alice.game_events) > before_events
            and alice.game_events[-1] == (3, 0.0)
            and len(alice.abilities) > before_abilities
            and alice.abilities[-1][0] == 0x00,
            timeout=3.0,
        )
        set_gamemode(bob, "survival")
        assert bob.health == 20.0 and alice.health == 20.0
        alice.send_attack(bob_eid)
        bob.pump(until=lambda: bob.health == 18.0, timeout=3.0)
        alice.pump(
            until=lambda: alice.damage_events
            and alice.damage_events[-1]
            == (bob_eid, 34, alice_eid + 1, alice_eid + 1),
            timeout=3.0,
        )
        assert bob_eid in bob.hurt_animations
        assert alice_eid in bob.swings
        for hit in range(2, 11):
            time.sleep(0.43)
            alice.send_attack(bob_eid)
            target_health = max(0.0, 20.0 - 2.0 * hit)
            if hit < 10:
                bob.pump(
                    until=lambda h=target_health: abs(bob.health - h) < 1e-4,
                    timeout=2.0,
                )
                alice.pump(timeout=0.02)
            else:
                bob.pump(
                    until=lambda: bob.health == 0.0 and bob.combat_death is not None,
                    timeout=2.0,
                )
        assert bob.combat_death[0] == bob_eid
        assert bob.combat_death[1] == "Bob was slain by Alice"
        alice.pump(
            until=lambda: any("Bob was slain by Alice" in m for m in alice.messages),
            timeout=3.0,
        )
        bob.pump(
            until=lambda: any("Bob was slain by Alice" in m for m in bob.messages),
            timeout=3.0,
        )
        before_respawns = bob.respawn_count
        bob.send_client_command(0)
        bob.pump(
            until=lambda: bob.respawn_count > before_respawns and bob.health == 20.0,
            timeout=5.0,
        )
        assert abs(bob.position[0] - spawn_x) < 1e-6
        assert abs(bob.position[1] - spawn_y) < 1e-6
        assert abs(bob.position[2] - spawn_z) < 1e-6
        bob.pump(timeout=0.2)
        print("java PvP: ok (damage, health sync, death message, respawn)")

        # ----- Movement is broadcast to the other player -----
        bx, by, bz = bob.position[0], bob.position[1], bob.position[2]
        new_bx, new_bz = bx + 3.5, bz + 2.5
        bob.send(
            0x1F,
            struct.pack(">dddff", new_bx, by, new_bz, 90.0, -10.0) + b"\x01",
        )
        alice.pump(
            until=lambda: abs(alice.entities[bob_eid]["x"] - new_bx) < 1e-6
            and abs(alice.entities[bob_eid]["z"] - new_bz) < 1e-6
            and abs(alice.entities[bob_eid]["yaw"] - 90.0) < 1e-3
            and alice.entities[bob_eid]["head_yaw"] == 64,
            timeout=3.0,
        )
        ax, ay, az = alice.position[0], alice.position[1], alice.position[2]
        new_ax, new_az = ax - 2.5, az + 1.5
        alice.send(
            0x1F,
            struct.pack(">dddff", new_ax, ay, new_az, -45.0, 5.0) + b"\x01",
        )
        bob.pump(
            until=lambda: abs(bob.entities[alice_eid]["x"] - new_ax) < 1e-6
            and abs(bob.entities[alice_eid]["z"] - new_az) < 1e-6
            and abs(bob.entities[alice_eid]["yaw"] - (-45.0)) < 1e-3,
            timeout=3.0,
        )
        alice.pump(timeout=0.1)
        print("java player movement broadcast: ok")

        # ----- Chat broadcast between both online players -----
        alice.send_chat("hello from m2")
        alice.pump(until=lambda: any("hello from m2" in m for m in alice.messages))
        bob.pump(until=lambda: any("hello from m2" in m for m in bob.messages))
        assert "<Alice> hello from m2" in alice.messages
        assert "<Alice> hello from m2" in bob.messages
        print("java chat broadcast: ok")

        # Unknown command reply.
        alice.send_command("doesnotexist")
        alice.pump(until=lambda: any("Unknown command" in m for m in alice.messages))
        assert "Unknown command: /doesnotexist" in alice.messages
        print("java command stub: ok")

        # Status reflects both online players.
        assert status_online(host, port) == 2

        # ----- Bob disconnects: Alice must see the entity removed -----
        bob.close()
        alice.pump(
            until=lambda: bob_eid not in alice.entities
            and bob.profile_uuid not in alice.player_info_uuids,
            timeout=3.0,
        )
        assert bob.profile_uuid in alice.removed_info_uuids
        assert status_online(host, port) == 1
        print("java multiplayer disconnect sync: ok")

        # ----- Chunk streaming while walking across a chunk border -----
        # Alice's earlier movement already crossed into another chunk; wait
        # for that first streamed batch to settle.
        initial_square = {
            (spawn_chunk[0] + dx, spawn_chunk[1] + dz)
            for dx in range(-args.view_distance, args.view_distance + 1)
            for dz in range(-args.view_distance, args.view_distance + 1)
        }
        current_center = (int(new_ax // 16), int(new_az // 16))
        current_square = {
            (current_center[0] + dx, current_center[1] + dz)
            for dx in range(-args.view_distance, args.view_distance + 1)
            for dz in range(-args.view_distance, args.view_distance + 1)
        }
        first_new = len(current_square - initial_square)
        alice.pump(
            until=lambda: alice.chunk_center == current_center
            and len(alice.chunks) >= expected_chunks + first_new
            and list(alice.batch_sizes[1:]) == ([first_new] if first_new else []),
            timeout=10.0,
        )
        baseline_chunks = len(alice.chunks)
        baseline_batches = len(alice.batch_sizes)
        baseline_forgotten = len(alice.forgotten_chunks)
        old_chunks = current_square
        move_x = new_ax + 17.0
        alice.send(0x1E, struct.pack(">ddd", move_x, ay, new_az) + b"\x01")
        new_center = (int(move_x // 16), current_center[1])
        assert new_center != current_center
        new_square = {
            (new_center[0] + dx, new_center[1] + dz)
            for dx in range(-args.view_distance, args.view_distance + 1)
            for dz in range(-args.view_distance, args.view_distance + 1)
        }
        expected_new = len(new_square - old_chunks)
        expected_dropped = len(old_chunks - new_square)
        alice.pump(
            until=lambda: alice.chunk_center == new_center
            and len(alice.chunks) >= baseline_chunks + expected_new
            and len(alice.forgotten_chunks) >= baseline_forgotten + expected_dropped
            and len(alice.batch_sizes) == baseline_batches + 1,
            timeout=10.0,
        )
        assert alice.batch_sizes[-1] == expected_new, (alice.batch_sizes, expected_new)
        assert len(alice.forgotten_chunks) >= baseline_forgotten + expected_dropped
        latest = alice.chunks[-1]
        assert (latest["x"], latest["z"]) in new_square
        check_generated_chunk(latest)
        print(
            f"java chunk streaming: ok ({expected_new} new, "
            f"{expected_dropped} forgotten)"
        )
    finally:
        alice.close()
        bob.close()
    deadline = time.time() + 3
    while time.time() < deadline and status_online(host, port) != 0:
        time.sleep(0.05)
    assert status_online(host, port) == 0
    print("java online counter: ok")


def test_mobs(args: argparse.Namespace) -> None:
    host, port = args.host, args.port
    client = JavaClient(host, port, "MobTester")
    try:
        client.configure()
        expected_chunks = (2 * args.view_distance + 1) ** 2
        client.pump(
            until=lambda: client.login_play is not None
            and client.next_teleport is not None
            and len(client.chunks) >= expected_chunks
            and bool(client.batch_sizes),
            timeout=10.0,
        )

        def mobs_of(c: JavaClient, zombie=None):
            result = {}
            for eid, ent in c.entities.items():
                if ent["type"] not in MOB_ENTITY_TYPES:
                    continue
                if zombie is True and ent["type"] != ZOMBIE_ENTITY_TYPE:
                    continue
                if zombie is False and ent["type"] == ZOMBIE_ENTITY_TYPE:
                    continue
                result[eid] = ent
            return result

        # Mobs spawn on the authoritative 20 TPS tick and are sent via Add Entity.
        client.pump(
            until=lambda: bool(mobs_of(client, zombie=False))
            and bool(mobs_of(client, zombie=True)),
            timeout=5.0,
        )
        # At least one mob receives Entity Position Sync from the server.
        client.pump(
            until=lambda: any("on_ground" in ent for ent in mobs_of(client).values()),
            timeout=3.0,
        )
        assert client.health == 20.0
        set_gamemode(client, "creative")

        # Kill the weakest animal: damage/hurt packets, Remove Entities and drops.
        animals = mobs_of(client, zombie=False)
        target_id, target = min(
            animals.items(), key=lambda pair: MOB_ENTITY_TYPES[pair[1]["type"]][0]
        )
        target_type = target["type"]
        max_health, expected_drops = MOB_ENTITY_TYPES[target_type]
        hits = (max_health + 1) // 2
        client_eid = client.login_play["entity_id"]

        def move_near(ent: dict, offset_x: float) -> None:
            client.send(
                0x1F,
                struct.pack(
                    ">dddff",
                    ent["x"] + offset_x,
                    ent["y"],
                    ent["z"],
                    0.0,
                    0.0,
                )
                + b"\x01",
            )

        for hit in range(hits):
            if hit:
                time.sleep(0.43)
            ent = client.entities.get(target_id)
            assert ent is not None, "animal disappeared before it was killed"
            move_near(ent, 1.5)
            before = len(client.damage_events)
            before_hurt = len(client.hurt_animations)
            client.send_attack(target_id)
            client.pump(
                until=lambda: len(client.damage_events) > before
                and client.damage_events[-1][0] == target_id
                and len(client.hurt_animations) > before_hurt
                and client.hurt_animations[-1] == target_id,
                timeout=2.0,
            )
            assert client.damage_events[-1] == (
                target_id,
                34,
                client_eid + 1,
                client_eid + 1,
            )
            assert target_id in client.hurt_animations

        def item_meta(c: JavaClient, entity_id: int):
            return [entries for target, entries in c.entity_data if target == entity_id]

        seen_drops = set()
        deadline = time.time() + 3.0
        while time.time() < deadline:
            client.pump(timeout=0.05)
            for eid, ent in client.entities.items():
                if ent["type"] != 72:
                    continue
                for entries in item_meta(client, eid):
                    if entries and entries[0][0] == 8 and entries[0][2] is not None:
                        seen_drops.add(entries[0][2][0])
            for item_id, _count in client.inventory.values():
                seen_drops.add(item_id)
            if target_id not in client.entities and all(
                item_id in seen_drops for item_id in expected_drops
            ):
                break
        assert target_id not in client.entities, "dead animal must be removed"
        for item_id in expected_drops:
            assert item_id in seen_drops, (target_type, expected_drops, seen_drops)
        assert client.health == 20.0
        print("java mobs: ok (spawn, movement sync, combat, death, drops)")

        # A zombie attacks a nearby survival player with mob_attack damage type.
        zombies = list(mobs_of(client, zombie=True).items())
        assert zombies, "expected a visible zombie"

        def isolation(item):
            zid, zent = item
            distances = [
                (zent["x"] - other["x"]) ** 2 + (zent["z"] - other["z"]) ** 2
                for oid, other in zombies
                if oid != zid
            ]
            return min(distances, default=1e9)

        zombie_id, zombie = max(zombies, key=isolation)
        health_before = client.health
        set_gamemode(client, "survival")
        ent = client.entities.get(zombie_id)
        assert ent is not None
        move_near(ent, 1.0)
        client.pump(
            until=lambda: any(
                event == (client_eid, 28, zombie_id + 1, zombie_id + 1)
                for event in client.damage_events
            )
            and client.health < health_before,
            timeout=3.0,
        )
        assert client.health == health_before - 3.0, client.health
        assert client_eid in client.hurt_animations
        assert zombie_id in client.swings
        print("java zombie attack: ok (mob_attack damage, health sync, swing)")
    finally:
        client.close()
    deadline = time.time() + 3
    while time.time() < deadline and status_online(host, port) != 0:
        time.sleep(0.05)
    assert status_online(host, port) == 0


def test_rejections(args: argparse.Namespace) -> None:
    host, port = args.host, args.port
    # Wrong protocol: structured login disconnect JSON.
    client = JavaClient(host, port, "OldClient")
    try:
        frame = client.start_login(protocol=776, login_start=False)
        reader = Reader(frame)
        assert reader.varint() == 0
        reason = json.loads(reader.string())
        assert "Incompatible Java client" in reason["text"], reason
        assert reader.remaining() == 0
    finally:
        client.close()
    print("java protocol rejection: ok")

    # Missing known data pack: configuration disconnect with NBT text.
    client = JavaClient(host, port, "NoPack")
    try:
        client.state = "config"
        frame = client.start_login()
        reader = Reader(frame)
        assert reader.varint() == 2
        send_packet(client.sock, packet(3))
        # Skip select-known-packs by declining all packs.
        client.state = "config"
        while True:
            frame = recv_frame(client.sock)
            reader = Reader(frame)
            packet_id = reader.varint()
            if packet_id == 0x0F:
                count = reader.varint()
                for _ in range(count):
                    reader.string(), reader.string(), reader.string()
                client.send(0x07, encode_varint(0))
            elif packet_id == 0x02:
                reason = read_nbt_text(reader)
                assert "requires the vanilla 26.3 data pack" in reason, reason
                assert reader.remaining() == 0
                break
            elif packet_id == 0x03:
                raise AssertionError("server finished configuration without the data pack")
    finally:
        client.close()
    print("java known-pack rejection: ok")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=25565)
    parser.add_argument("--view-distance", type=int, default=8)
    args = parser.parse_args()
    try:
        test_rejections(args)
        test_full_join(args)
        test_mobs(args)
    except Exception as error:  # noqa: BLE001 - smoke script prints any failure
        print(f"smoke test failed: {type(error).__name__}: {error}", file=sys.stderr)
        return 1
    print("M2 smoke test passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
