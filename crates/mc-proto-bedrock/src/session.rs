//! RakNet reliable session layer for Bedrock: offline connection handshake,
//! datagram/frame/ACK codecs, reliable ordered delivery, fragmentation and
//! retransmission.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

use crate::raknet::RAKNET_MAGIC;
use thiserror::Error;

pub const ID_CONNECTED_PING: u8 = 0x00;
pub const ID_UNCONNECTED_PING: u8 = 0x01;
pub const ID_CONNECTED_PONG: u8 = 0x03;
pub const ID_OPEN_CONNECTION_REQUEST_1: u8 = 0x05;
pub const ID_OPEN_CONNECTION_REPLY_1: u8 = 0x06;
pub const ID_OPEN_CONNECTION_REQUEST_2: u8 = 0x07;
pub const ID_OPEN_CONNECTION_REPLY_2: u8 = 0x08;
pub const ID_CONNECTION_REQUEST: u8 = 0x09;
pub const ID_CONNECTION_REQUEST_ACCEPTED: u8 = 0x10;
pub const ID_NEW_INCOMING_CONNECTION: u8 = 0x13;
pub const ID_DISCONNECT_NOTIFICATION: u8 = 0x15;
pub const ID_INCOMPATIBLE_PROTOCOL: u8 = 0x19;
pub const RAKNET_PROTOCOL_VERSION: u8 = 11;
pub const MAX_MTU: u16 = 1492;

const FLAG_DATAGRAM: u8 = 0x80;
const FLAG_ACK: u8 = 0x40;
const FLAG_NACK: u8 = 0x20;
const FLAG_NEEDS_B_AND_AS: u8 = 0x04;
const FLAG_SPLIT: u8 = 0x10;

// Reliabilities.
pub const RELIABILITY_UNRELIABLE: u8 = 0;
pub const RELIABILITY_UNRELIABLE_SEQUENCED: u8 = 1;
pub const RELIABILITY_RELIABLE: u8 = 2;
pub const RELIABILITY_RELIABLE_ORDERED: u8 = 3;
const ORDER_CHANNEL: u8 = 0;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SessionError {
    #[error("datagram is malformed: {0}")]
    Malformed(&'static str),
    #[error("unexpected RakNet packet id {0:#04x}")]
    UnexpectedId(u8),
    #[error("invalid RakNet magic")]
    InvalidMagic,
    #[error("unsupported RakNet protocol version {0}")]
    UnsupportedProtocol(u8),
    #[error("address is malformed")]
    BadAddress,
    #[error("split packet is invalid")]
    BadSplit,
}

fn be16(data: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes([data[offset], data[offset + 1]])
}
fn be32(data: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(data[offset..offset + 4].try_into().expect("4 bytes"))
}
fn be64(data: &[u8], offset: usize) -> u64 {
    u64::from_be_bytes(data[offset..offset + 8].try_into().expect("8 bytes"))
}
fn read_u24le(data: &[u8], offset: usize) -> u32 {
    u32::from(data[offset])
        | (u32::from(data[offset + 1]) << 8)
        | (u32::from(data[offset + 2]) << 16)
}
fn write_u24le(out: &mut Vec<u8>, value: u32) {
    out.push(value as u8);
    out.push((value >> 8) as u8);
    out.push((value >> 16) as u8);
}

pub fn encode_addr(addr: SocketAddr) -> Vec<u8> {
    let mut out = Vec::with_capacity(29);
    match addr.ip() {
        IpAddr::V4(ip) => {
            let octets = ip.octets();
            out.push(4);
            out.extend(octets.iter().map(|b| !*b));
            out.extend_from_slice(&addr.port().to_be_bytes());
        }
        IpAddr::V6(ip) => {
            if let Some(v4) = ip.to_ipv4_mapped() {
                return encode_addr(SocketAddr::new(IpAddr::V4(v4), addr.port()));
            }
            out.push(6);
            out.extend_from_slice(&23u16.to_le_bytes());
            out.extend_from_slice(&addr.port().to_be_bytes());
            out.extend_from_slice(&[0u8; 4]); // flow info
            out.extend_from_slice(&ip.octets());
            out.extend_from_slice(&[0u8; 4]); // scope id
        }
    }
    out
}

fn zero_addr() -> Vec<u8> {
    vec![4, 255, 255, 255, 255, 0, 0]
}

pub fn decode_addr(data: &[u8]) -> Result<(SocketAddr, usize), SessionError> {
    let version = *data.first().ok_or(SessionError::BadAddress)?;
    if version == 4 || version == 0 {
        if data.len() < 7 {
            return Err(SessionError::BadAddress);
        }
        let ip = Ipv4Addr::new(!data[1], !data[2], !data[3], !data[4]);
        let port = be16(data, 5);
        Ok((SocketAddr::new(IpAddr::V4(ip), port), 7))
    } else if version == 6 {
        if data.len() < 29 {
            return Err(SessionError::BadAddress);
        }
        let port = be16(data, 3);
        let ip = Ipv6Addr::from(<[u8; 16]>::try_from(&data[9..25]).expect("16 bytes"));
        Ok((SocketAddr::new(IpAddr::V6(ip), port), 29))
    } else {
        Err(SessionError::BadAddress)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct OpenConnectionRequest1 {
    pub protocol: u8,
    pub mtu: u16,
}

pub fn parse_open_connection_request_1(
    packet: &[u8],
) -> Result<OpenConnectionRequest1, SessionError> {
    if packet.first() != Some(&ID_OPEN_CONNECTION_REQUEST_1) {
        return Err(SessionError::UnexpectedId(
            packet.first().copied().unwrap_or(0),
        ));
    }
    if packet.len() < 18 {
        return Err(SessionError::Malformed("OCR1 too short"));
    }
    if packet[1..17] != RAKNET_MAGIC {
        return Err(SessionError::InvalidMagic);
    }
    let protocol = packet[17];
    let mtu = (packet.len() + 28).min(u16::MAX as usize) as u16;
    Ok(OpenConnectionRequest1 { protocol, mtu })
}

pub fn encode_open_connection_reply_1(server_guid: u64, mtu: u16) -> Vec<u8> {
    let mut out = vec![ID_OPEN_CONNECTION_REPLY_1];
    out.extend_from_slice(&RAKNET_MAGIC);
    out.extend_from_slice(&server_guid.to_be_bytes());
    out.push(0); // no RakNet security cookie
    out.extend_from_slice(&mtu.to_be_bytes());
    out
}

#[derive(Debug, Clone, Copy)]
pub struct OpenConnectionRequest2 {
    pub address: SocketAddr,
    pub mtu: u16,
    pub client_guid: i64,
}

pub fn parse_open_connection_request_2(
    packet: &[u8],
) -> Result<OpenConnectionRequest2, SessionError> {
    if packet.first() != Some(&ID_OPEN_CONNECTION_REQUEST_2) {
        return Err(SessionError::UnexpectedId(
            packet.first().copied().unwrap_or(0),
        ));
    }
    if packet.len() < 18 {
        return Err(SessionError::Malformed("OCR2 too short"));
    }
    if packet[1..17] != RAKNET_MAGIC {
        return Err(SessionError::InvalidMagic);
    }
    let (address, used) = decode_addr(&packet[17..])?;
    let rest = &packet[17 + used..];
    if rest.len() < 10 {
        return Err(SessionError::Malformed("OCR2 missing mtu/guid"));
    }
    let mtu = be16(rest, 0);
    let client_guid = be64(rest, 2) as i64;
    Ok(OpenConnectionRequest2 {
        address,
        mtu,
        client_guid,
    })
}

pub fn encode_open_connection_reply_2(
    server_guid: u64,
    client_addr: SocketAddr,
    mtu: u16,
) -> Vec<u8> {
    let mut out = vec![ID_OPEN_CONNECTION_REPLY_2];
    out.extend_from_slice(&RAKNET_MAGIC);
    out.extend_from_slice(&server_guid.to_be_bytes());
    out.extend_from_slice(&encode_addr(client_addr));
    out.extend_from_slice(&mtu.to_be_bytes());
    out.push(0); // no security
    out
}

pub fn encode_incompatible_protocol(server_guid: u64) -> Vec<u8> {
    let mut out = vec![ID_INCOMPATIBLE_PROTOCOL];
    out.push(RAKNET_PROTOCOL_VERSION);
    out.extend_from_slice(&RAKNET_MAGIC);
    out.extend_from_slice(&server_guid.to_be_bytes());
    out
}

#[derive(Debug, Clone, Copy)]
pub struct ConnectionRequest {
    pub client_guid: i64,
    pub request_time: i64,
    pub secure: bool,
}

pub fn parse_connection_request(packet: &[u8]) -> Result<ConnectionRequest, SessionError> {
    if packet.first() != Some(&ID_CONNECTION_REQUEST) {
        return Err(SessionError::UnexpectedId(
            packet.first().copied().unwrap_or(0),
        ));
    }
    if packet.len() < 18 {
        return Err(SessionError::Malformed("ConnectionRequest too short"));
    }
    Ok(ConnectionRequest {
        client_guid: be64(packet, 1) as i64,
        request_time: be64(packet, 9) as i64,
        secure: packet[17] != 0,
    })
}

pub fn encode_connection_request_accepted(
    client_addr: SocketAddr,
    ping_time: i64,
    pong_time: i64,
) -> Vec<u8> {
    let mut out = vec![ID_CONNECTION_REQUEST_ACCEPTED];
    out.extend_from_slice(&encode_addr(client_addr));
    out.extend_from_slice(&0u16.to_be_bytes()); // system index
    for _ in 0..20 {
        out.extend_from_slice(&zero_addr());
    }
    out.extend_from_slice(&ping_time.to_be_bytes());
    out.extend_from_slice(&pong_time.to_be_bytes());
    out
}

pub fn encode_connected_ping(ping_time: i64) -> Vec<u8> {
    let mut out = vec![ID_CONNECTED_PING];
    out.extend_from_slice(&ping_time.to_be_bytes());
    out
}

pub fn encode_connected_pong(ping_time: i64, pong_time: i64) -> Vec<u8> {
    let mut out = vec![ID_CONNECTED_PONG];
    out.extend_from_slice(&ping_time.to_be_bytes());
    out.extend_from_slice(&pong_time.to_be_bytes());
    out
}

/// One RakNet encapsulated frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub reliability: u8,
    pub message_index: u32,
    pub sequence_index: u32,
    pub order_index: u32,
    pub split: bool,
    pub split_count: u32,
    pub split_id: u16,
    pub split_index: u32,
    pub content: Vec<u8>,
}

impl Frame {
    pub fn reliable_ordered(order_index: u32, message_index: u32, content: Vec<u8>) -> Self {
        Self {
            reliability: RELIABILITY_RELIABLE_ORDERED,
            message_index,
            sequence_index: 0,
            order_index,
            split: false,
            split_count: 0,
            split_id: 0,
            split_index: 0,
            content,
        }
    }

    pub fn encode(&self, out: &mut Vec<u8>) {
        let mut header = self.reliability << 5;
        if self.split {
            header |= FLAG_SPLIT;
        }
        out.push(header);
        out.extend_from_slice(&((self.content.len() as u16) << 3).to_be_bytes());
        if matches!(
            self.reliability,
            RELIABILITY_RELIABLE | RELIABILITY_RELIABLE_ORDERED | 4
        ) {
            write_u24le(out, self.message_index);
        }
        if matches!(self.reliability, RELIABILITY_UNRELIABLE_SEQUENCED | 4) {
            write_u24le(out, self.sequence_index);
        }
        if matches!(
            self.reliability,
            RELIABILITY_UNRELIABLE_SEQUENCED | RELIABILITY_RELIABLE_ORDERED | 4
        ) {
            write_u24le(out, self.order_index);
            out.push(ORDER_CHANNEL);
        }
        if self.split {
            out.extend_from_slice(&self.split_count.to_be_bytes());
            out.extend_from_slice(&self.split_id.to_be_bytes());
            out.extend_from_slice(&self.split_index.to_be_bytes());
        }
        out.extend_from_slice(&self.content);
    }

    pub fn decode(data: &[u8], pos: &mut usize) -> Result<Self, SessionError> {
        if *pos + 3 > data.len() {
            return Err(SessionError::Malformed("frame header"));
        }
        let header = data[*pos];
        *pos += 1;
        let reliability = (header & 0xE0) >> 5;
        let split = header & FLAG_SPLIT != 0;
        let length = (be16(data, *pos) >> 3) as usize;
        *pos += 2;
        if length == 0 {
            return Err(SessionError::Malformed("zero frame length"));
        }
        let reliable = matches!(
            reliability,
            RELIABILITY_RELIABLE | RELIABILITY_RELIABLE_ORDERED | 4
        );
        let sequenced = matches!(reliability, RELIABILITY_UNRELIABLE_SEQUENCED | 4);
        let ordered = sequenced || reliability == RELIABILITY_RELIABLE_ORDERED;
        let mut message_index = 0;
        let mut sequence_index = 0;
        let mut order_index = 0;
        if reliable {
            if *pos + 3 > data.len() {
                return Err(SessionError::Malformed("message index"));
            }
            message_index = read_u24le(data, *pos);
            *pos += 3;
        }
        if sequenced {
            if *pos + 3 > data.len() {
                return Err(SessionError::Malformed("sequence index"));
            }
            sequence_index = read_u24le(data, *pos);
            *pos += 3;
        }
        if ordered {
            if *pos + 4 > data.len() {
                return Err(SessionError::Malformed("order index"));
            }
            order_index = read_u24le(data, *pos);
            *pos += 4;
        }
        let (mut split_count, mut split_id, mut split_index) = (0, 0, 0);
        if split {
            if *pos + 10 > data.len() {
                return Err(SessionError::Malformed("split header"));
            }
            split_count = be32(data, *pos);
            split_id = be16(data, *pos + 4);
            split_index = be32(data, *pos + 6);
            *pos += 10;
        }
        if *pos + length > data.len() {
            return Err(SessionError::Malformed("frame content"));
        }
        let content = data[*pos..*pos + length].to_vec();
        *pos += length;
        Ok(Self {
            reliability,
            message_index,
            sequence_index,
            order_index,
            split,
            split_count,
            split_id,
            split_index,
            content,
        })
    }
}

pub fn encode_ack(sequences: &[u32]) -> Vec<u8> {
    let mut seqs: Vec<u32> = sequences.to_vec();
    seqs.sort_unstable();
    seqs.dedup();
    let mut records = Vec::new();
    let mut count = 0u16;
    let mut index = 0usize;
    while index < seqs.len() {
        let start = seqs[index];
        let mut end = start;
        while index + 1 < seqs.len() && seqs[index + 1] == end.wrapping_add(1) {
            index += 1;
            end = seqs[index];
        }
        if start == end {
            records.push(1u8);
            write_u24le(&mut records, start & 0xFF_FFFF);
        } else {
            records.push(0u8);
            write_u24le(&mut records, start & 0xFF_FFFF);
            write_u24le(&mut records, end & 0xFF_FFFF);
        }
        count += 1;
        index += 1;
    }
    let mut out = Vec::with_capacity(3 + records.len());
    out.push(FLAG_DATAGRAM | FLAG_ACK);
    out.extend_from_slice(&count.to_be_bytes());
    out.extend_from_slice(&records);
    out
}

pub fn encode_nack(sequences: &[u32]) -> Vec<u8> {
    let mut out = encode_ack(sequences);
    out[0] = FLAG_DATAGRAM | FLAG_NACK;
    out
}

pub fn decode_ack(data: &[u8]) -> Result<Vec<u32>, SessionError> {
    // `data` includes the leading flag byte.
    if data.len() < 3 {
        return Err(SessionError::Malformed("ack too short"));
    }
    let count = be16(data, 1) as usize;
    let mut pos = 3usize;
    let mut out = Vec::new();
    for _ in 0..count {
        if pos >= data.len() {
            return Err(SessionError::Malformed("ack record truncated"));
        }
        let kind = data[pos];
        pos += 1;
        if kind == 1 {
            if pos + 3 > data.len() {
                return Err(SessionError::Malformed("ack single truncated"));
            }
            out.push(read_u24le(data, pos));
            pos += 3;
        } else if kind == 0 {
            if pos + 6 > data.len() {
                return Err(SessionError::Malformed("ack range truncated"));
            }
            let start = read_u24le(data, pos);
            let end = read_u24le(data, pos + 3);
            pos += 6;
            if end < start || end - start > 8192 {
                return Err(SessionError::Malformed("ack range invalid"));
            }
            for seq in start..=end {
                out.push(seq);
            }
        } else {
            return Err(SessionError::Malformed("ack record type"));
        }
    }
    Ok(out)
}

pub fn encode_datagram(sequence: u32, frames: &[Frame]) -> Vec<u8> {
    let mut out = vec![FLAG_DATAGRAM | FLAG_NEEDS_B_AND_AS];
    write_u24le(&mut out, sequence & 0xFF_FFFF);
    for frame in frames {
        frame.encode(&mut out);
    }
    out
}

#[derive(Debug, Clone, Copy)]
pub struct DatagramHeader {
    pub sequence: u32,
    pub frames_offset: usize,
}

pub fn parse_datagram_header(packet: &[u8]) -> Result<DatagramHeader, SessionError> {
    if packet.first().copied().unwrap_or(0) & FLAG_DATAGRAM == 0 {
        return Err(SessionError::Malformed("not a datagram"));
    }
    if packet.len() < 4 {
        return Err(SessionError::Malformed("datagram too short"));
    }
    Ok(DatagramHeader {
        sequence: read_u24le(packet, 1),
        frames_offset: 4,
    })
}

pub const RETRANSMIT_AFTER: Duration = Duration::from_millis(250);

/// Per-peer RakNet reliable session state.
pub struct RakNetSession {
    pub peer: SocketAddr,
    mtu: u16,
    send_seq: u32,
    message_index: u32,
    order_index: u32,
    outstanding: BTreeMap<u32, (Vec<u8>, Instant)>,
    ack_queue: Vec<u32>,
    received_seqs: HashSet<u32>,
    seq_order: VecDeque<u32>,
    expected_order: u32,
    pending_ordered: BTreeMap<u32, Vec<u8>>,
    splits: HashMap<u16, Vec<Option<Vec<u8>>>>,
    pub connected: bool,
    pub handshake_done: bool,
}

impl RakNetSession {
    pub fn new(peer: SocketAddr, mtu: u16) -> Self {
        Self {
            peer,
            mtu: mtu.clamp(576, MAX_MTU),
            send_seq: 0,
            message_index: 0,
            order_index: 0,
            outstanding: BTreeMap::new(),
            ack_queue: Vec::new(),
            received_seqs: HashSet::new(),
            seq_order: VecDeque::new(),
            expected_order: 0,
            pending_ordered: BTreeMap::new(),
            splits: HashMap::new(),
            connected: false,
            handshake_done: false,
        }
    }

    fn effective_mtu(&self) -> usize {
        (self.mtu as usize).saturating_sub(28)
    }

    /// Feed one received UDP datagram. Returns ordered user packets ready for
    /// the application, including RakNet control packets.
    pub fn handle_datagram(&mut self, packet: &[u8]) -> Result<Vec<Vec<u8>>, SessionError> {
        let first = packet
            .first()
            .copied()
            .ok_or(SessionError::Malformed("empty datagram"))?;
        if first & FLAG_DATAGRAM == 0 {
            return Err(SessionError::Malformed("not a datagram"));
        }
        if first & FLAG_ACK != 0 {
            let seqs = decode_ack(packet)?;
            for seq in seqs {
                self.outstanding.remove(&(seq & 0xFF_FFFF));
            }
            return Ok(Vec::new());
        }
        if first & FLAG_NACK != 0 {
            let seqs = decode_ack(packet)?;
            let now = Instant::now();
            let mut out = Vec::new();
            for seq in seqs {
                let key = seq & 0xFF_FFFF;
                if let Some((data, sent_at)) = self.outstanding.get_mut(&key) {
                    out.push(data.clone());
                    *sent_at = now;
                }
            }
            return Ok(out);
        }
        let header = parse_datagram_header(packet)?;
        if !self.received_seqs.insert(header.sequence) {
            return Ok(Vec::new());
        }
        self.seq_order.push_back(header.sequence);
        if self.seq_order.len() > 8192 {
            if let Some(old) = self.seq_order.pop_front() {
                self.received_seqs.remove(&old);
            }
        }
        self.ack_queue.push(header.sequence);

        let mut ordered_payloads = Vec::new();
        let mut pos = header.frames_offset;
        while pos < packet.len() {
            let frame = Frame::decode(packet, &mut pos)?;
            if frame.split {
                self.handle_split(frame, &mut ordered_payloads)?;
            } else {
                self.deliver_frame(frame, &mut ordered_payloads)?;
            }
        }
        Ok(ordered_payloads)
    }

    fn handle_split(&mut self, frame: Frame, out: &mut Vec<Vec<u8>>) -> Result<(), SessionError> {
        if frame.split_count == 0
            || frame.split_count > 512
            || frame.split_index >= frame.split_count
        {
            return Err(SessionError::BadSplit);
        }
        let entry = self
            .splits
            .entry(frame.split_id)
            .or_insert_with(|| vec![None; frame.split_count as usize]);
        if entry.len() != frame.split_count as usize {
            return Err(SessionError::BadSplit);
        }
        entry[frame.split_index as usize] = Some(frame.content.clone());
        if entry.iter().any(Option::is_none) {
            return Ok(());
        }
        let parts = self.splits.remove(&frame.split_id).expect("entry exists");
        let mut full = Vec::new();
        for part in parts.into_iter().flatten() {
            full.extend_from_slice(&part);
        }
        let mut complete = frame;
        complete.content = full;
        complete.split = false;
        self.deliver_frame(complete, out)
    }

    fn deliver_frame(&mut self, frame: Frame, out: &mut Vec<Vec<u8>>) -> Result<(), SessionError> {
        if frame.reliability == RELIABILITY_RELIABLE_ORDERED {
            if frame.order_index < self.expected_order {
                return Ok(());
            }
            if frame.order_index > self.expected_order {
                self.pending_ordered
                    .entry(frame.order_index)
                    .or_insert(frame.content);
                return Ok(());
            }
            out.push(frame.content);
            self.expected_order = self.expected_order.wrapping_add(1);
            while let Some(content) = self.pending_ordered.remove(&self.expected_order) {
                out.push(content);
                self.expected_order = self.expected_order.wrapping_add(1);
            }
            Ok(())
        } else {
            out.push(frame.content);
            Ok(())
        }
    }

    /// ACK packets that should be sent to the peer now.
    pub fn take_acks(&mut self) -> Vec<Vec<u8>> {
        if self.ack_queue.is_empty() {
            return Vec::new();
        }
        let seqs = std::mem::take(&mut self.ack_queue);
        vec![encode_ack(&seqs)]
    }

    fn send_frames(&mut self, frames: Vec<Frame>, now: Instant, datagrams: &mut Vec<Vec<u8>>) {
        let mut index = 0;
        while index < frames.len() {
            // Pack as many frames as fit into one datagram.
            let mut batch = Vec::new();
            let mut size = 4usize; // datagram header
            while index < frames.len() {
                let mut encoded = Vec::new();
                frames[index].encode(&mut encoded);
                if !batch.is_empty() && size + encoded.len() > self.effective_mtu() {
                    break;
                }
                size += encoded.len();
                batch.push(frames[index].clone());
                index += 1;
            }
            let seq = self.send_seq & 0xFF_FFFF;
            self.send_seq = self.send_seq.wrapping_add(1) & 0xFF_FFFF;
            let datagram = encode_datagram(seq, &batch);
            self.outstanding.insert(seq, (datagram.clone(), now));
            datagrams.push(datagram);
        }
    }

    /// Queue one user payload as a reliably ordered, possibly fragmented
    /// packet. Returns datagrams to send.
    pub fn send_user(&mut self, payload: &[u8]) -> Vec<Vec<u8>> {
        let now = Instant::now();
        let order_index = self.order_index & 0xFF_FFFF;
        self.order_index = self.order_index.wrapping_add(1) & 0xFF_FFFF;
        let max_payload = self.effective_mtu().saturating_sub(24);
        let mut frames = Vec::new();
        if payload.len() <= max_payload {
            let message_index = self.message_index & 0xFF_FFFF;
            self.message_index = self.message_index.wrapping_add(1) & 0xFF_FFFF;
            frames.push(Frame::reliable_ordered(
                order_index,
                message_index,
                payload.to_vec(),
            ));
        } else {
            let split_count = payload.len().div_ceil(max_payload) as u32;
            let split_id = (self.send_seq.wrapping_mul(31) ^ order_index) as u16;
            for (split_index, chunk) in payload.chunks(max_payload).enumerate() {
                let message_index = self.message_index & 0xFF_FFFF;
                self.message_index = self.message_index.wrapping_add(1) & 0xFF_FFFF;
                frames.push(Frame {
                    reliability: RELIABILITY_RELIABLE_ORDERED,
                    message_index,
                    sequence_index: 0,
                    order_index,
                    split: true,
                    split_count,
                    split_id,
                    split_index: split_index as u32,
                    content: chunk.to_vec(),
                });
            }
        }
        let mut datagrams = Vec::new();
        self.send_frames(frames, now, &mut datagrams);
        datagrams
    }

    /// Periodic retransmission of unacknowledged datagrams.
    pub fn tick(&mut self, now: Instant) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for (seq, (data, sent_at)) in self.outstanding.iter_mut() {
            if now.duration_since(*sent_at) >= RETRANSMIT_AFTER {
                out.push(data.clone());
                *sent_at = now;
                let _ = seq;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_roundtrip() {
        for addr in [
            "127.0.0.1:19132".parse::<SocketAddr>().unwrap(),
            "0.0.0.0:1".parse::<SocketAddr>().unwrap(),
            "[::1]:19133".parse::<SocketAddr>().unwrap(),
        ] {
            let enc = encode_addr(addr);
            let (dec, used) = decode_addr(&enc).unwrap();
            assert_eq!(used, enc.len());
            assert_eq!(dec, addr);
        }
        // IPv4 bytes are bitwise inverted on the wire.
        let enc = encode_addr("127.0.0.1:19132".parse().unwrap());
        assert_eq!(&enc[..5], &[4, 128, 255, 255, 254]);
        assert_eq!(&enc[5..], &19132u16.to_be_bytes());
    }

    #[test]
    fn offline_handshake_codecs_roundtrip() {
        let mut ocr1 = vec![ID_OPEN_CONNECTION_REQUEST_1];
        ocr1.extend_from_slice(&RAKNET_MAGIC);
        ocr1.push(RAKNET_PROTOCOL_VERSION);
        ocr1.resize(1000, 0);
        let parsed = parse_open_connection_request_1(&ocr1).unwrap();
        assert_eq!(parsed.protocol, 11);
        assert_eq!(parsed.mtu, 1028);
        let reply1 = encode_open_connection_reply_1(0x1122334455667788, 1200);
        assert_eq!(reply1[0], ID_OPEN_CONNECTION_REPLY_1);
        assert_eq!(reply1[17..25], 0x1122334455667788u64.to_be_bytes());
        assert_eq!(reply1[25], 0);
        assert_eq!(be16(&reply1, 26), 1200);

        let client_addr: SocketAddr = "192.168.1.5:54321".parse().unwrap();
        let mut ocr2 = vec![ID_OPEN_CONNECTION_REQUEST_2];
        ocr2.extend_from_slice(&RAKNET_MAGIC);
        ocr2.extend_from_slice(&encode_addr(client_addr));
        ocr2.extend_from_slice(&1400u16.to_be_bytes());
        ocr2.extend_from_slice(&(-123456789012345i64).to_be_bytes());
        let req = parse_open_connection_request_2(&ocr2).unwrap();
        assert_eq!(req.address, client_addr);
        assert_eq!(req.mtu, 1400);
        assert_eq!(req.client_guid, -123456789012345);
        let reply2 = encode_open_connection_reply_2(77, client_addr, 1400);
        assert_eq!(reply2[0], ID_OPEN_CONNECTION_REPLY_2);

        let cra = encode_connection_request_accepted(client_addr, 111, 222);
        assert_eq!(cra[0], ID_CONNECTION_REQUEST_ACCEPTED);
        assert_eq!(be64(&cra, cra.len() - 16) as i64, 111);
        assert_eq!(be64(&cra, cra.len() - 8) as i64, 222);

        let ping = encode_connected_ping(555);
        assert_eq!(
            ping,
            [&[ID_CONNECTED_PING][..], &555i64.to_be_bytes()].concat()
        );
        let pong = encode_connected_pong(555, 777);
        assert_eq!(pong.len(), 17);
    }

    #[test]
    fn ack_codec_ranges_and_singles() {
        let encoded = encode_ack(&[5, 1, 2, 3, 9, 10]);
        assert_eq!(encoded[0], 0xC0);
        let decoded = decode_ack(&encoded).unwrap();
        assert_eq!(decoded, vec![1, 2, 3, 5, 9, 10]);
        let nack = encode_nack(&[4]);
        assert_eq!(nack[0], 0xA0);
        assert_eq!(decode_ack(&nack).unwrap(), vec![4]);
    }

    #[test]
    fn reliable_ordered_and_fragmented_session() {
        let server_addr: SocketAddr = "127.0.0.1:19132".parse().unwrap();
        let client_addr: SocketAddr = "127.0.0.1:40000".parse().unwrap();
        let mut server = RakNetSession::new(client_addr, 600);
        let mut client = RakNetSession::new(server_addr, 600);
        // Client sends a large (fragmented) payload, then a small one.
        let big = vec![7u8; 3000];
        let small = b"hello".to_vec();
        let d1 = client.send_user(&big);
        let d2 = client.send_user(&small);
        assert!(d1.len() > 1, "payload should be fragmented");
        let mut delivered = Vec::new();
        for datagram in d1.into_iter().chain(d2) {
            delivered.extend(server.handle_datagram(&datagram).unwrap());
            let acks = server.take_acks();
            assert!(!acks.is_empty());
            for ack in acks {
                assert!(client.handle_datagram(&ack).unwrap().is_empty());
            }
        }
        assert_eq!(delivered, vec![big, small]);
        // Retransmission: a fresh client datagram not acked gets resent.
        let mut client2 = RakNetSession::new(server_addr, 600);
        let ds = client2.send_user(b"retry");
        assert_eq!(ds.len(), 1);
        let later = Instant::now() + RETRANSMIT_AFTER + Duration::from_millis(1);
        let resent = client2.tick(later);
        assert_eq!(resent, ds);
    }

    #[test]
    fn out_of_order_ordered_frames_are_reassembled() {
        let client_addr: SocketAddr = "127.0.0.1:40000".parse().unwrap();
        let mut server = RakNetSession::new(client_addr, 1400);
        let mut client = RakNetSession::new("127.0.0.1:19132".parse().unwrap(), 1400);
        let d1 = client.send_user(b"first");
        let d2 = client.send_user(b"second");
        let mut out = Vec::new();
        out.extend(server.handle_datagram(&d2[0]).unwrap());
        assert!(out.is_empty());
        out.extend(server.handle_datagram(&d1[0]).unwrap());
        assert_eq!(out, vec![b"first".to_vec(), b"second".to_vec()]);
    }
}
