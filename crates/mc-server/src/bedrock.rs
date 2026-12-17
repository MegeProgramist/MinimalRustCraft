//! Bedrock Edition UDP frontend: RakNet discovery, reliable session layer,
//! encryption handshake and login/resource-pack phase.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mc_core::{BEDROCK_PROTOCOL, BEDROCK_VERSION};
use mc_proto_bedrock::crypto::BatchCodec;
use mc_proto_bedrock::handshake::HandshakeKeys;
use mc_proto_bedrock::login::parse_login_request;
use mc_proto_bedrock::packets::*;
use mc_proto_bedrock::raknet::{
    encode_unconnected_pong, parse_unconnected_ping, BedrockAdvertisement,
};
use mc_proto_bedrock::session::{
    encode_connected_pong, encode_connection_request_accepted, encode_incompatible_protocol,
    encode_open_connection_reply_1, encode_open_connection_reply_2, parse_connection_request,
    parse_open_connection_request_1, parse_open_connection_request_2, RakNetSession,
    ID_CONNECTED_PING, ID_CONNECTED_PONG, ID_CONNECTION_REQUEST, ID_DISCONNECT_NOTIFICATION,
    ID_NEW_INCOMING_CONNECTION, ID_OPEN_CONNECTION_REQUEST_1, ID_OPEN_CONNECTION_REQUEST_2,
    RAKNET_PROTOCOL_VERSION,
};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

use crate::shutdown::wait_for_shutdown;
use crate::state::{OnlineGuard, ServerState};
use crate::ServerError;

const RECV_BUFFER_LEN: usize = 4096;
const COMPRESSION_THRESHOLD: u16 = 256;

type SessionMap = Arc<Mutex<HashMap<SocketAddr, mpsc::UnboundedSender<Vec<u8>>>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    AwaitConnectionRequest,
    AwaitNewIncoming,
    WaitNetworkSettings,
    WaitLogin,
    WaitClientHandshake,
    WaitResourcePackResponse,
    PlayNotImplemented,
}

struct LoginSession {
    peer: SocketAddr,
    raknet: RakNetSession,
    batch: BatchCodec,
    state: Arc<ServerState>,
    phase: Phase,
    guard: Option<OnlineGuard>,
    keys: Option<HandshakeKeys>,
    name: String,
    uuid: [u8; 16],
    started: Instant,
    resource_responses: u8,
    close_after_send: bool,
}

impl LoginSession {
    fn new(peer: SocketAddr, mtu: u16, state: Arc<ServerState>) -> Self {
        Self {
            peer,
            raknet: RakNetSession::new(peer, mtu),
            batch: BatchCodec::new(),
            state,
            phase: Phase::AwaitConnectionRequest,
            guard: None,
            keys: None,
            name: String::new(),
            uuid: [0u8; 16],
            started: Instant::now(),
            resource_responses: 0,
            close_after_send: false,
        }
    }

    fn timestamp_ms(&self) -> i64 {
        self.started.elapsed().as_millis() as i64
    }

    fn send_packets(&mut self, packets: &[Vec<u8>], outgoing: &mut Vec<Vec<u8>>) {
        let refs: Vec<&[u8]> = packets.iter().map(Vec::as_slice).collect();
        if let Ok(payload) = self.batch.encode(&refs) {
            outgoing.extend(self.raknet.send_user(&payload));
        }
    }

    fn on_ordered_payload(&mut self, payload: &[u8], outgoing: &mut Vec<Vec<u8>>) {
        if payload.is_empty() {
            return;
        }
        // RakNet connected ping/pong/control payloads.
        if payload[0] == ID_CONNECTED_PING && payload.len() >= 9 {
            let ping_time = i64::from_be_bytes(payload[1..9].try_into().expect("8 bytes"));
            let pong = encode_connected_pong(ping_time, self.timestamp_ms());
            outgoing.extend(self.raknet.send_user(&pong));
            return;
        }
        if payload[0] == ID_CONNECTED_PONG {
            return;
        }
        if payload[0] == ID_DISCONNECT_NOTIFICATION {
            self.close_after_send = true;
            return;
        }
        if payload[0] == ID_CONNECTION_REQUEST && self.phase == Phase::AwaitConnectionRequest {
            match parse_connection_request(payload) {
                Ok(request) => {
                    let response = encode_connection_request_accepted(
                        self.peer,
                        request.request_time,
                        self.timestamp_ms(),
                    );
                    outgoing.extend(self.raknet.send_user(&response));
                    self.phase = Phase::AwaitNewIncoming;
                    tracing::debug!(peer = %self.peer, guid = request.client_guid, "Bedrock connection request accepted");
                }
                Err(error) => {
                    tracing::debug!(peer = %self.peer, %error, "invalid RakNet connection request");
                }
            }
            return;
        }
        if payload[0] == ID_NEW_INCOMING_CONNECTION && self.phase == Phase::AwaitNewIncoming {
            self.raknet.connected = true;
            self.phase = Phase::WaitNetworkSettings;
            tracing::debug!(peer = %self.peer, "Bedrock RakNet session connected");
            return;
        }
        if payload[0] != 0xFE {
            tracing::debug!(peer = %self.peer, id = payload[0], "ignoring RakNet payload");
            return;
        }
        let packets = match self.batch.decode(payload) {
            Ok(packets) => packets,
            Err(error) => {
                tracing::debug!(peer = %self.peer, %error, "failed to decode Bedrock batch");
                return;
            }
        };
        for packet in packets {
            self.on_game_packet(&packet, outgoing);
        }
    }

    fn on_game_packet(&mut self, packet_bytes: &[u8], outgoing: &mut Vec<Vec<u8>>) {
        let Some((packet_id, body)) = split_packet(packet_bytes) else {
            return;
        };
        match self.phase {
            Phase::WaitNetworkSettings => {
                if packet_id != ID_REQUEST_NETWORK_SETTINGS {
                    tracing::debug!(peer = %self.peer, packet_id, "unexpected Bedrock packet before NetworkSettings");
                    return;
                }
                let Some(protocol) = decode_request_network_settings(body) else {
                    return;
                };
                if protocol != BEDROCK_PROTOCOL {
                    let status = if protocol > BEDROCK_PROTOCOL {
                        PLAY_STATUS_LOGIN_FAILED_SERVER_OLD
                    } else {
                        PLAY_STATUS_LOGIN_FAILED_CLIENT_OLD
                    };
                    self.send_packets(&[encode_play_status(status)], outgoing);
                    self.close_after_send = true;
                    return;
                }
                // Sent uncompressed; compression applies to following packets.
                self.send_packets(&[encode_network_settings(COMPRESSION_THRESHOLD)], outgoing);
                self.batch.enable_compression(COMPRESSION_THRESHOLD);
                self.phase = Phase::WaitLogin;
            }
            Phase::WaitLogin => {
                if packet_id != ID_LOGIN {
                    tracing::debug!(peer = %self.peer, packet_id, "unexpected Bedrock packet while waiting for Login");
                    return;
                }
                let Some((protocol, request)) = decode_login_body(body) else {
                    tracing::debug!(peer = %self.peer, "malformed Bedrock Login packet");
                    return;
                };
                if protocol != BEDROCK_PROTOCOL {
                    self.send_packets(
                        &[encode_play_status(PLAY_STATUS_LOGIN_FAILED_SERVER_OLD)],
                        outgoing,
                    );
                    self.close_after_send = true;
                    return;
                }
                let login = match parse_login_request(request) {
                    Ok(login) => login,
                    Err(error) => {
                        tracing::warn!(peer = %self.peer, %error, "invalid Bedrock login request");
                        return;
                    }
                };
                let Some(guard) = self.state.try_add_bedrock() else {
                    self.send_packets(
                        &[encode_play_status(7)], // LoginFailed_ServerFullSubClient
                        outgoing,
                    );
                    self.close_after_send = true;
                    return;
                };
                let keys = match HandshakeKeys::generate() {
                    Ok(keys) => keys,
                    Err(error) => {
                        tracing::warn!(peer = %self.peer, %error, "failed to generate Bedrock handshake keys");
                        return;
                    }
                };
                let jwt = match keys.server_jwt() {
                    Ok(jwt) => jwt,
                    Err(error) => {
                        tracing::warn!(peer = %self.peer, %error, "failed to build Bedrock handshake JWT");
                        return;
                    }
                };
                let key = match keys.derive_key(&login.public_key_der) {
                    Ok(key) => key,
                    Err(error) => {
                        tracing::warn!(peer = %self.peer, %error, "invalid Bedrock client public key");
                        return;
                    }
                };
                self.name = login.name;
                self.uuid = login.uuid;
                self.guard = Some(guard);
                self.send_packets(&[encode_server_to_client_handshake(&jwt)], outgoing);
                // All subsequent packets in both directions are encrypted.
                self.batch.enable_encryption(key);
                self.keys = Some(keys);
                self.phase = Phase::WaitClientHandshake;
                tracing::debug!(peer = %self.peer, player = %self.name, xuid = %login.xuid, "Bedrock login accepted, sent handshake");
            }
            Phase::WaitClientHandshake => {
                if packet_id != ID_CLIENT_TO_SERVER_HANDSHAKE {
                    tracing::debug!(peer = %self.peer, packet_id, "waiting for ClientToServerHandshake");
                    return;
                }
                self.phase = Phase::WaitResourcePackResponse;
                self.send_packets(
                    &[
                        encode_play_status(PLAY_STATUS_LOGIN_SUCCESS),
                        encode_resource_packs_info(),
                    ],
                    outgoing,
                );
                tracing::debug!(peer = %self.peer, player = %self.name, "Bedrock encryption established");
            }
            Phase::WaitResourcePackResponse => {
                if packet_id == ID_RESOURCE_PACK_CLIENT_RESPONSE {
                    self.resource_responses += 1;
                    if self.resource_responses == 1 {
                        self.send_packets(&[encode_resource_pack_stack()], outgoing);
                    } else {
                        self.phase = Phase::PlayNotImplemented;
                        let online = self.state.bedrock_online();
                        tracing::info!(
                            peer = %self.peer,
                            player = %self.name,
                            uuid = %Uuid::from_bytes(self.uuid),
                            online,
                            "Bedrock login reached play phase (world join not implemented yet)"
                        );
                    }
                }
            }
            Phase::PlayNotImplemented => {
                tracing::debug!(peer = %self.peer, packet_id, "Bedrock play packet ignored (play phase not implemented)");
            }
            _ => {}
        }
    }
}

/// Answer RakNet discovery pings and serve Bedrock sessions until shutdown.
pub async fn serve(
    socket: UdpSocket,
    state: Arc<ServerState>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), ServerError> {
    let local_addr = socket.local_addr()?;
    let socket = Arc::new(socket);
    let sessions: SessionMap = Arc::new(Mutex::new(HashMap::new()));
    tracing::info!(
        address = %local_addr,
        edition = "bedrock",
        protocol = BEDROCK_PROTOCOL,
        version = BEDROCK_VERSION,
        "listening (RakNet)"
    );

    let mut buf = vec![0u8; RECV_BUFFER_LEN];
    loop {
        tokio::select! {
            _ = wait_for_shutdown(&mut shutdown) => {
                tracing::info!("Bedrock listener stopping");
                return Ok(());
            }
            received = socket.recv_from(&mut buf) => {
                let (len, peer) = match received {
                    Ok(value) => value,
                    Err(error) => {
                        tracing::warn!(%error, "Bedrock recv_from failed");
                        tokio::time::sleep(Duration::from_millis(10)).await;
                        continue;
                    }
                };
                let datagram = &buf[..len];
                let Some(&first) = datagram.first() else { continue; };
                match first {
                    0x01 | 0x02 => {
                        let mut ping_packet = datagram.to_vec();
                        ping_packet[0] = 0x01;
                        match parse_unconnected_ping(&ping_packet) {
                            Ok(ping) => {
                                let mut advertisement = advertisement(&state, local_addr.port());
                                advertisement.server_id = state.server_guid;
                                let pong = encode_unconnected_pong(
                                    ping.time,
                                    state.server_guid,
                                    &advertisement.to_motd(),
                                );
                                let _ = socket.send_to(&pong, peer).await;
                            }
                            Err(error) => {
                                tracing::debug!(%peer, %error, "ignored invalid RakNet ping");
                            }
                        }
                    }
                    ID_OPEN_CONNECTION_REQUEST_1 => {
                        match parse_open_connection_request_1(datagram) {
                            Ok(request) => {
                                let response = if request.protocol != RAKNET_PROTOCOL_VERSION {
                                    encode_incompatible_protocol(state.server_guid)
                                } else {
                                    encode_open_connection_reply_1(
                                        state.server_guid,
                                        request.mtu.min(mc_proto_bedrock::session::MAX_MTU),
                                    )
                                };
                                let _ = socket.send_to(&response, peer).await;
                            }
                            Err(error) => {
                                tracing::debug!(%peer, %error, "invalid OpenConnectionRequest1");
                            }
                        }
                    }
                    ID_OPEN_CONNECTION_REQUEST_2 => {
                        match parse_open_connection_request_2(datagram) {
                            Ok(request) => {
                                let mtu = request.mtu.min(mc_proto_bedrock::session::MAX_MTU);
                                let response =
                                    encode_open_connection_reply_2(state.server_guid, peer, mtu);
                                let _ = socket.send_to(&response, peer).await;
                                let mut map = sessions.lock().expect("session map poisoned");
                                if !map.contains_key(&peer) {
                                    let (tx, rx) = mpsc::unbounded_channel::<Vec<u8>>();
                                    map.insert(peer, tx.clone());
                                    drop(map);
                                    let socket = Arc::clone(&socket);
                                    let state = Arc::clone(&state);
                                    let shutdown = shutdown.clone();
                                    let sessions = Arc::clone(&sessions);
                                    tokio::spawn(async move {
                                        session_task(
                                            socket, state, peer, mtu, rx, shutdown, sessions, tx,
                                        )
                                        .await;
                                    });
                                }
                            }
                            Err(error) => {
                                tracing::debug!(%peer, %error, "invalid OpenConnectionRequest2");
                            }
                        }
                    }
                    other if other & 0x80 != 0 => {
                        let sender = sessions
                            .lock()
                            .expect("session map poisoned")
                            .get(&peer)
                            .cloned();
                        if let Some(sender) = sender {
                            let _ = sender.send(datagram.to_vec());
                        }
                    }
                    _ => {
                        tracing::debug!(%peer, first = first, "ignoring unhandled RakNet datagram");
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn session_task(
    socket: Arc<UdpSocket>,
    state: Arc<ServerState>,
    peer: SocketAddr,
    mtu: u16,
    mut rx: mpsc::UnboundedReceiver<Vec<u8>>,
    mut shutdown: watch::Receiver<bool>,
    sessions: SessionMap,
    own_sender: mpsc::UnboundedSender<Vec<u8>>,
) {
    let mut session = LoginSession::new(peer, mtu, Arc::clone(&state));
    let mut tick = tokio::time::interval(Duration::from_millis(50));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let mut outgoing: Vec<Vec<u8>> = Vec::new();
        tokio::select! {
            _ = wait_for_shutdown(&mut shutdown) => break,
            incoming = rx.recv() => {
                let Some(datagram) = incoming else { break; };
                match session.raknet.handle_datagram(&datagram) {
                    Ok(payloads) => {
                        for payload in payloads {
                            session.on_ordered_payload(&payload, &mut outgoing);
                        }
                    }
                    Err(error) => {
                        tracing::debug!(%peer, %error, "invalid RakNet datagram");
                    }
                }
            }
            _ = tick.tick() => {
                let now = Instant::now();
                outgoing.extend(session.raknet.tick(now));
                // Idle timeout for sessions that never finish login.
                if session.guard.is_none() && session.started.elapsed() > Duration::from_secs(15) {
                    tracing::debug!(%peer, "Bedrock login timed out");
                    break;
                }
            }
        }
        outgoing.extend(session.raknet.take_acks());
        for datagram in outgoing {
            let _ = socket.send_to(&datagram, peer).await;
        }
        if session.close_after_send {
            break;
        }
    }

    if let Some(guard) = session.guard.take() {
        tracing::info!(
            player = %session.name,
            uuid = %Uuid::from_bytes(session.uuid),
            online = state.bedrock_online().saturating_sub(1),
            "Bedrock player left"
        );
        drop(guard);
    }
    let mut map = sessions.lock().expect("session map poisoned");
    if let Some(sender) = map.get(&peer) {
        if sender.same_channel(&own_sender) {
            map.remove(&peer);
        }
    }
}

fn advertisement(state: &ServerState, port: u16) -> BedrockAdvertisement {
    let (gamemode, gamemode_id) = match state.config.world.gamemode.as_str() {
        "creative" => ("Creative", 2),
        "adventure" => ("Adventure", 3),
        "spectator" => ("Spectator", 4),
        _ => ("Survival", 1),
    };
    BedrockAdvertisement {
        edition: "MCPE".to_owned(),
        motd_line_1: state.config.bedrock.motd.clone(),
        protocol: BEDROCK_PROTOCOL,
        version: BEDROCK_VERSION.to_owned(),
        online_players: state.bedrock_online(),
        max_players: state.config.bedrock.max_players,
        server_id: state.server_guid,
        motd_line_2: format!("{} world", state.config.world.name),
        gamemode: gamemode.to_owned(),
        gamemode_id,
        port_v4: port,
        port_v6: port,
    }
}

#[allow(dead_code)]
fn unix_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_core::Config;
    use mc_proto_bedrock::crypto::{decode_jwt, encode_varuint};
    use mc_proto_bedrock::handshake::decode_public_key_base64;
    use mc_proto_bedrock::packets::{put_bytes, put_int32_be, read_string, split_packet};
    use mc_proto_bedrock::session::encode_addr;
    use p384::pkcs8::{DecodePublicKey, EncodePublicKey};
    use p384::{PublicKey, SecretKey};
    use sha2::{Digest, Sha256};

    fn fake_jwt(header: serde_json::Value, payload: serde_json::Value) -> String {
        use base64::Engine;
        let enc = |v: &serde_json::Value| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
        };
        format!("{}.{}.c2ln", enc(&header), enc(&payload))
    }

    fn login_request(public_key_b64: &str) -> Vec<u8> {
        let chain_token = fake_jwt(
            serde_json::json!({"alg": "ES384", "x5u": public_key_b64}),
            serde_json::json!({"identityPublicKey": public_key_b64}),
        );
        let chain = serde_json::to_vec(&serde_json::json!({"chain": [chain_token]})).unwrap();
        let raw = fake_jwt(
            serde_json::json!({"alg": "ES384"}),
            serde_json::json!({
                "ThirdPartyName": "BedrockTest",
                "SelfSignedId": "aaaaaaaa-bbbb-3ccc-8ddd-eeeeeeeeeeee",
                "DeviceId": "test-device",
                "DeviceOS": 7
            }),
        );
        let mut data = Vec::new();
        data.extend_from_slice(&(chain.len() as i32).to_le_bytes());
        data.extend_from_slice(&chain);
        data.extend_from_slice(&(raw.len() as i32).to_le_bytes());
        data.extend_from_slice(raw.as_bytes());
        data
    }

    async fn send_payload(sock: &UdpSocket, rk: &mut RakNetSession, payload: &[u8]) {
        for datagram in rk.send_user(payload) {
            sock.send(&datagram).await.unwrap();
        }
    }

    async fn recv_ordered(sock: &UdpSocket, rk: &mut RakNetSession, buf: &mut [u8]) -> Vec<u8> {
        loop {
            let n = tokio::time::timeout(Duration::from_secs(3), sock.recv(buf))
                .await
                .expect("timed out waiting for server datagram")
                .expect("recv");
            match rk.handle_datagram(&buf[..n]) {
                Ok(payloads) => {
                    for ack in rk.take_acks() {
                        let _ = sock.send(&ack).await;
                    }
                    if let Some(payload) = payloads.into_iter().next() {
                        return payload;
                    }
                }
                Err(_) => continue,
            }
        }
    }

    async fn recv_batch(
        sock: &UdpSocket,
        rk: &mut RakNetSession,
        batch: &mut BatchCodec,
        buf: &mut [u8],
    ) -> Vec<Vec<u8>> {
        let payload = recv_ordered(sock, rk, buf).await;
        assert_eq!(
            payload.first(),
            Some(&0xFE),
            "server payload must be a batch"
        );
        batch.decode(&payload).expect("decode server batch")
    }

    async fn send_batch(
        sock: &UdpSocket,
        rk: &mut RakNetSession,
        batch: &mut BatchCodec,
        packets: &[Vec<u8>],
    ) {
        let refs: Vec<&[u8]> = packets.iter().map(Vec::as_slice).collect();
        let payload = batch.encode(&refs).unwrap();
        send_payload(sock, rk, &payload).await;
    }

    #[tokio::test]
    async fn bedrock_handshake_login_and_resource_pack_sequence() {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let server_addr = socket.local_addr().unwrap();
        let state = Arc::new(ServerState::new(Config::default()).unwrap());
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let server_task = tokio::spawn(serve(socket, Arc::clone(&state), shutdown_rx));

        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        sock.connect(server_addr).await.unwrap();
        let mut buf = [0u8; 4096];

        // 1. OpenConnectionRequest1.
        let mut ocr1 = vec![0x05];
        ocr1.extend_from_slice(&mc_proto_bedrock::raknet::RAKNET_MAGIC);
        ocr1.push(RAKNET_PROTOCOL_VERSION);
        ocr1.resize(1000, 0);
        sock.send(&ocr1).await.unwrap();
        let n = tokio::time::timeout(Duration::from_secs(2), sock.recv(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(buf[0], 0x06);
        assert_eq!(u16::from_be_bytes([buf[n - 2], buf[n - 1]]), 1028);

        // 2. OpenConnectionRequest2.
        let mut ocr2 = vec![0x07];
        ocr2.extend_from_slice(&mc_proto_bedrock::raknet::RAKNET_MAGIC);
        ocr2.extend_from_slice(&encode_addr(server_addr));
        ocr2.extend_from_slice(&1400u16.to_be_bytes());
        ocr2.extend_from_slice(&(-12345i64).to_be_bytes());
        sock.send(&ocr2).await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), sock.recv(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(buf[0], 0x08);

        // 3. RakNet connection request / accepted / new incoming connection.
        let mut client_rk = RakNetSession::new(server_addr, 1400);
        let mut cr = vec![ID_CONNECTION_REQUEST];
        cr.extend_from_slice(&(-12345i64).to_be_bytes());
        cr.extend_from_slice(&1000i64.to_be_bytes());
        cr.push(0);
        send_payload(&sock, &mut client_rk, &cr).await;
        let cra = recv_ordered(&sock, &mut client_rk, &mut buf).await;
        assert_eq!(cra[0], 0x10);
        send_payload(&sock, &mut client_rk, &[ID_NEW_INCOMING_CONNECTION]).await;

        // 4. RequestNetworkSettings -> NetworkSettings.
        let mut client_batch = BatchCodec::new();
        let mut rns = Vec::new();
        encode_varuint(ID_REQUEST_NETWORK_SETTINGS, &mut rns);
        put_int32_be(&mut rns, BEDROCK_PROTOCOL);
        send_batch(&sock, &mut client_rk, &mut client_batch, &[rns]).await;
        let packets = recv_batch(&sock, &mut client_rk, &mut client_batch, &mut buf).await;
        assert_eq!(packets.len(), 1);
        let (id, body) = split_packet(&packets[0]).unwrap();
        assert_eq!(id, ID_NETWORK_SETTINGS);
        assert_eq!(
            u16::from_le_bytes([body[0], body[1]]),
            COMPRESSION_THRESHOLD
        );
        client_batch.enable_compression(COMPRESSION_THRESHOLD);

        // 5. Login -> ServerToClientHandshake.
        let client_secret = SecretKey::random(&mut p384::elliptic_curve::rand_core::OsRng);
        let client_der = client_secret
            .public_key()
            .to_public_key_der()
            .unwrap()
            .as_bytes()
            .to_vec();
        let key_b64 = {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD.encode(&client_der)
        };
        let request = login_request(&key_b64);
        let mut login_body = Vec::new();
        put_int32_be(&mut login_body, BEDROCK_PROTOCOL);
        put_bytes(&mut login_body, &request);
        let mut login_packet = Vec::new();
        encode_varuint(ID_LOGIN, &mut login_packet);
        login_packet.extend_from_slice(&login_body);
        send_batch(&sock, &mut client_rk, &mut client_batch, &[login_packet]).await;
        let packets = recv_batch(&sock, &mut client_rk, &mut client_batch, &mut buf).await;
        assert_eq!(packets.len(), 1);
        let (id, body) = split_packet(&packets[0]).unwrap();
        assert_eq!(id, ID_SERVER_TO_CLIENT_HANDSHAKE);
        let mut pos = 0;
        let jwt = read_string(body, &mut pos).unwrap();
        assert_eq!(pos, body.len());
        let (header, payload) = decode_jwt(&jwt).unwrap();
        let server_key_b64 = header["x5u"].as_str().unwrap();
        let server_der = decode_public_key_base64(server_key_b64).unwrap();
        let server_pub = PublicKey::from_public_key_der(&server_der).unwrap();
        let salt_b64 = payload["salt"].as_str().unwrap();
        let salt = {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD_NO_PAD
                .decode(salt_b64)
                .or_else(|_| base64::engine::general_purpose::STANDARD.decode(salt_b64))
                .unwrap()
        };
        let shared =
            p384::ecdh::diffie_hellman(client_secret.to_nonzero_scalar(), server_pub.as_affine());
        let mut hasher = Sha256::new();
        hasher.update(&salt);
        hasher.update(shared.raw_secret_bytes());
        let key: [u8; 32] = hasher.finalize().into();
        client_batch.enable_encryption(key);

        // 6. ClientToServerHandshake (first encrypted packet) -> PlayStatus + ResourcePacksInfo.
        let mut cts = Vec::new();
        encode_varuint(ID_CLIENT_TO_SERVER_HANDSHAKE, &mut cts);
        send_batch(&sock, &mut client_rk, &mut client_batch, &[cts]).await;
        let packets = recv_batch(&sock, &mut client_rk, &mut client_batch, &mut buf).await;
        assert_eq!(packets.len(), 2, "expected PlayStatus + ResourcePacksInfo");
        let (id0, body0) = split_packet(&packets[0]).unwrap();
        assert_eq!(id0, ID_PLAY_STATUS);
        assert_eq!(
            i32::from_be_bytes(body0[0..4].try_into().unwrap()),
            PLAY_STATUS_LOGIN_SUCCESS
        );
        let (id1, _) = split_packet(&packets[1]).unwrap();
        assert_eq!(id1, ID_RESOURCE_PACKS_INFO);
        assert_eq!(state.bedrock_online(), 1);

        // 7. First resource-pack response -> ResourcePackStack; second completes handshake.
        let mut rpc1 = Vec::new();
        encode_varuint(ID_RESOURCE_PACK_CLIENT_RESPONSE, &mut rpc1);
        // Response body is opaque to the server; include a small payload.
        rpc1.extend_from_slice(&[1, 0]);
        send_batch(&sock, &mut client_rk, &mut client_batch, &[rpc1.clone()]).await;
        let packets = recv_batch(&sock, &mut client_rk, &mut client_batch, &mut buf).await;
        assert_eq!(packets.len(), 1);
        let (id, _) = split_packet(&packets[0]).unwrap();
        assert_eq!(id, ID_RESOURCE_PACK_STACK);

        let mut rpc2 = Vec::new();
        encode_varuint(ID_RESOURCE_PACK_CLIENT_RESPONSE, &mut rpc2);
        rpc2.extend_from_slice(&[4, 0]);
        send_batch(&sock, &mut client_rk, &mut client_batch, &[rpc2]).await;
        // Give the server task time to process the post-handshake packet.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(state.bedrock_online(), 1);

        let _ = shutdown_tx.send(true);
        let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
    }
}
