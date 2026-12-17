//! Handshake, status and login packets for Minecraft 1.21.1 (protocol 767), checked against
//! bytes produced by Mojang's own codecs. See `tests/fixtures/mc-1.21.1/README.md`.
//!
//! The clientbound packets must encode byte-for-byte to the fixtures. The serverbound packets
//! must decode the fixtures to the values they were generated from. Malformed input must be
//! rejected with an error rather than accepted or panicking.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use pumpkin_protocol::{
    ClientPacket, ConnectionState, MultiVersionJavaPacket, PacketDecodeError, Players, Property,
    RawPacket, Sample, ServerPacket, StatusResponse, VarInt, Version,
    java::{
        client::{
            login::{
                CEncryptionRequest, CLoginCookieRequest, CLoginDisconnect, CLoginPluginRequest,
                CLoginSuccess, CSetCompression,
            },
            status::CStatusResponse,
        },
        packet_decoder::TCPNetworkDecoder,
        packet_encoder::TCPNetworkEncoder,
        server::{
            handshake::SHandShake,
            login::{
                SEncryptionResponse, SLoginAcknowledged, SLoginCookieResponse,
                SLoginPluginResponse, SLoginStart,
            },
        },
    },
    ser::{NetworkReadExt, NetworkWriteExt},
};
use pumpkin_util::{text::TextComponent, version::JavaMinecraftVersion};
use uuid::Uuid;

const V: JavaMinecraftVersion = JavaMinecraftVersion::V_1_21;

macro_rules! fixture {
    ($name:literal) => {
        decode_hex(include_str!(concat!("fixtures/mc-1.21.1/", $name, ".hex")))
    };
}

fn decode_hex(text: &str) -> Vec<u8> {
    let text = text.trim();
    assert_eq!(text.len() % 2, 0, "odd hex length");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("valid hex"))
        .collect()
}

/// Splits a fixture into its packet id and body.
fn split_id(bytes: &[u8]) -> (i32, &[u8]) {
    let mut read = bytes;
    let id = read.get_var_int().expect("fixture has an id").0;
    (id, read)
}

/// Splits a fixture, asserting the id is the one Crucible assigns to `P` at 767.
fn body_of<P: MultiVersionJavaPacket>(bytes: &[u8]) -> &[u8] {
    let (id, body) = split_id(bytes);
    assert_eq!(id, P::to_id(V), "packet id differs from vanilla");
    body
}

fn encoded<P: ClientPacket>(packet: &P) -> Vec<u8> {
    let mut buf = Vec::new();
    packet.write_packet(&V, &mut buf).expect("packet encodes");
    buf
}

fn uuid() -> Uuid {
    Uuid::parse_str("069a79f4-44e9-4726-a5be-fca90e38aaf5").unwrap()
}

fn bytes(length: usize, seed: u8) -> Vec<u8> {
    (0..length).map(|i| seed.wrapping_add(i as u8)).collect()
}

fn string_body(text: &str) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.write_string(text).unwrap();
    buf
}

// ---- Handshake -----------------------------------------------------------------------------

fn read_handshake(bytes: &[u8]) -> SHandShake {
    SHandShake::read(&mut body_of::<SHandShake>(bytes), &V).expect("handshake decodes")
}

#[test]
fn handshake_intents_match_vanilla() {
    let status = read_handshake(&fixture!("handshake_status"));
    assert_eq!(status.protocol_version.0, 767);
    assert_eq!(&*status.server_address, "localhost");
    assert_eq!(status.server_port, 25565);
    assert_eq!(status.next_state, ConnectionState::Status);

    let login = read_handshake(&fixture!("handshake_login"));
    assert_eq!(&*login.server_address, "mc.example.com");
    assert_eq!(login.next_state, ConnectionState::Login);

    let transfer = read_handshake(&fixture!("handshake_transfer"));
    assert_eq!(transfer.next_state, ConnectionState::Transfer);
}

#[test]
fn handshake_with_other_protocol_version_still_decodes() {
    // Rejecting the version is the connection handler's job. The packet itself must report it
    // faithfully so that an incompatible client gets a proper disconnect.
    let packet = read_handshake(&fixture!("handshake_incompatible_protocol"));
    assert_eq!(packet.protocol_version.0, 766);
    assert_eq!(packet.next_state, ConnectionState::Login);
}

#[test]
fn handshake_encodes_like_vanilla() {
    let packet = SHandShake {
        protocol_version: VarInt(767),
        server_address: "mc.example.com".into(),
        server_port: 25565,
        next_state: ConnectionState::Login,
    };
    assert_eq!(encoded(&packet), fixture!("handshake_login"));
}

#[test]
fn handshake_rejects_unknown_intent() {
    for intent in [0, 4, 5, -1] {
        let mut body = Vec::new();
        body.write_var_int(&VarInt(767)).unwrap();
        body.write_string("localhost").unwrap();
        body.write_u16_be(25565).unwrap();
        body.write_var_int(&VarInt(intent)).unwrap();
        assert!(
            SHandShake::read(&mut body.as_slice(), &V).is_err(),
            "intent {intent} must be rejected"
        );
    }
}

#[test]
fn handshake_rejects_truncation_at_every_length() {
    let fixture = fixture!("handshake_login");
    let body = body_of::<SHandShake>(&fixture);
    for length in 0..body.len() {
        assert!(
            SHandShake::read(&mut &body[..length], &V).is_err(),
            "{length}-byte prefix must not decode"
        );
    }
}

#[test]
fn handshake_rejects_overlong_protocol_version_varint() {
    // Six continuation bytes exceed the five a VarInt may occupy.
    let mut body = vec![0x80, 0x80, 0x80, 0x80, 0x80, 0x01];
    body.extend(string_body("localhost"));
    body.extend([0x63, 0xdd, 0x01]);
    assert!(SHandShake::read(&mut body.as_slice(), &V).is_err());
}

#[test]
fn handshake_rejects_negative_and_oversized_address_length() {
    // -1 as a VarInt, then a length above the 32767 characters vanilla allows.
    for length in [vec![0xff, 0xff, 0xff, 0xff, 0x0f], vec![0xff, 0xff, 0x7f]] {
        let mut body = vec![0xff, 0x05];
        body.extend(length);
        body.extend(bytes(64, 0x61));
        assert!(SHandShake::read(&mut body.as_slice(), &V).is_err());
    }
}

// ---- Status --------------------------------------------------------------------------------

fn status_response_json() -> String {
    let fixture = fixture!("status_response");
    let mut body = body_of::<CStatusResponse>(&fixture);
    body.get_str().expect("status JSON").into_string()
}

#[test]
fn status_response_packet_encodes_like_vanilla() {
    let packet = CStatusResponse::new(status_response_json());
    assert_eq!(encoded(&packet), fixture!("status_response"));
}

fn crucible_status(enforce_secure_chat: bool) -> serde_json::Value {
    serde_json::to_value(StatusResponse {
        version: Some(Version {
            name: "1.21.1".into(),
            protocol: 767,
        }),
        players: Some(Players {
            max: 20,
            online: 1,
            sample: vec![Sample {
                name: "Notch".into(),
                id: uuid().to_string(),
            }],
        }),
        description: TextComponent::text("A Crucible Server"),
        favicon: None,
        enforce_secure_chat,
        contact: None,
    })
    .unwrap()
}

#[test]
fn status_json_uses_the_keys_vanilla_reads() {
    let vanilla: serde_json::Value = serde_json::from_str(&status_response_json()).unwrap();
    let ours = crucible_status(true);

    // Vanilla reads `enforcesSecureChat`; the camelCase `enforceSecureChat` is silently
    // ignored by the 1.21.1 codec, which then treats chat as unenforced.
    assert_eq!(ours["enforcesSecureChat"], serde_json::Value::Bool(true));
    assert!(ours.get("enforceSecureChat").is_none());
    for key in ["version", "players", "enforcesSecureChat"] {
        assert_eq!(ours[key], vanilla[key], "`{key}` differs from vanilla");
    }
    assert_eq!(ours["version"]["protocol"], 767);
    assert_eq!(ours["version"]["name"], "1.21.1");
}

#[test]
fn status_json_reports_unenforced_secure_chat() {
    let vanilla: serde_json::Value = serde_json::from_str(&{
        let fixture = fixture!("status_response_no_secure_chat");
        let mut body = body_of::<CStatusResponse>(&fixture);
        body.get_str().unwrap().into_string()
    })
    .unwrap();
    // Vanilla omits the key when it is false, and the client reads a missing key as false.
    assert!(vanilla.get("enforcesSecureChat").is_none());
    assert_eq!(crucible_status(false)["enforcesSecureChat"], false);
}

// ---- Login, serverbound --------------------------------------------------------------------

#[test]
fn login_start_decodes_vanilla_hello() {
    let fixture = fixture!("login_hello");
    let packet = SLoginStart::read(&mut body_of::<SLoginStart>(&fixture), &V).unwrap();
    assert_eq!(&*packet.name, "Notch");
    assert_eq!(packet.uuid, uuid());
}

#[test]
fn login_start_encodes_like_vanilla() {
    let packet = SLoginStart {
        name: "Notch".into(),
        uuid: uuid(),
    };
    assert_eq!(encoded(&packet), fixture!("login_hello"));
}

#[test]
fn login_start_rejects_malformed_input() {
    let fixture = fixture!("login_hello");
    let body = body_of::<SLoginStart>(&fixture);
    // Every strict prefix is truncated: name cut short, or the UUID missing or partial.
    for length in 0..body.len() {
        assert!(
            SLoginStart::read(&mut &body[..length], &V).is_err(),
            "{length}-byte prefix must not decode"
        );
    }

    // A 17th character is one more than a player name may have.
    let mut long_name = string_body("abcdefghijklmnopq");
    long_name.extend_from_slice(uuid().as_bytes());
    assert!(SLoginStart::read(&mut long_name.as_slice(), &V).is_err());

    // Vanilla counts UTF-16 code units, so an emoji (a surrogate pair) counts twice.
    let mut sixteen = string_body(&"😀".repeat(8));
    sixteen.extend_from_slice(uuid().as_bytes());
    assert!(SLoginStart::read(&mut sixteen.as_slice(), &V).is_ok());
    let mut seventeen = string_body(&"😀".repeat(9));
    seventeen.extend_from_slice(uuid().as_bytes());
    assert!(SLoginStart::read(&mut seventeen.as_slice(), &V).is_err());

    // Negative length, and a length far beyond the data present.
    let mut negative = vec![0xff, 0xff, 0xff, 0xff, 0x0f];
    negative.extend_from_slice(uuid().as_bytes());
    assert!(SLoginStart::read(&mut negative.as_slice(), &V).is_err());
    let mut oversized = vec![0xff, 0xff, 0x7f];
    oversized.extend_from_slice(b"abc");
    assert!(SLoginStart::read(&mut oversized.as_slice(), &V).is_err());

    // Not UTF-8.
    let mut invalid = vec![2, 0xc3, 0x28];
    invalid.extend_from_slice(uuid().as_bytes());
    assert!(SLoginStart::read(&mut invalid.as_slice(), &V).is_err());
}

#[test]
fn encryption_response_decodes_vanilla_key_packet() {
    let fixture = fixture!("login_key");
    let packet =
        SEncryptionResponse::read(&mut body_of::<SEncryptionResponse>(&fixture), &V).unwrap();
    assert_eq!(
        packet,
        SEncryptionResponse::Rsa {
            shared_secret: bytes(128, 7).into_boxed_slice(),
            verify_token: bytes(128, 9).into_boxed_slice(),
        }
    );
}

#[test]
fn encryption_response_encodes_like_vanilla() {
    let packet = SEncryptionResponse::Rsa {
        shared_secret: bytes(128, 7).into_boxed_slice(),
        verify_token: bytes(128, 9).into_boxed_slice(),
    };
    assert_eq!(encoded(&packet), fixture!("login_key"));
}

#[test]
fn encryption_response_rejects_malformed_input() {
    let fixture = fixture!("login_key");
    let body = body_of::<SEncryptionResponse>(&fixture);
    for length in [0, 1, 2, 100, 129, 130, 200, body.len() - 1] {
        assert!(
            SEncryptionResponse::read(&mut &body[..length], &V).is_err(),
            "{length}-byte prefix must not decode"
        );
    }

    // Arrays above 256 bytes, then negative and oversized prefixes.
    let oversized = |prefix: &[u8]| {
        let mut body = prefix.to_vec();
        body.extend(bytes(512, 0));
        body
    };
    for prefix in [
        vec![0x81, 0x02],                   // 257
        vec![0xff, 0xff, 0xff, 0xff, 0x0f], // -1
        vec![0xff, 0xff, 0xff, 0xff, 0x07], // i32::MAX
    ] {
        assert!(
            SEncryptionResponse::read(&mut oversized(&prefix).as_slice(), &V).is_err(),
            "prefix {prefix:?} must be rejected"
        );
    }

    // A valid secret followed by an oversized verify token.
    let mut token = body[..130].to_vec(); // two-byte length prefix plus 128 bytes
    token.extend(oversized(&[0x81, 0x02]));
    assert!(SEncryptionResponse::read(&mut token.as_slice(), &V).is_err());
}

#[test]
fn login_acknowledged_has_vanilla_id_and_empty_body() {
    let fixture = fixture!("login_acknowledged");
    assert!(body_of::<SLoginAcknowledged>(&fixture).is_empty());
    assert!(SLoginAcknowledged::read(&mut &[][..], &V).is_ok());
}

#[test]
fn cookie_response_decodes_vanilla_packets() {
    let fixture = fixture!("login_cookie_response");
    let packet =
        SLoginCookieResponse::read(&mut body_of::<SLoginCookieResponse>(&fixture), &V).unwrap();
    assert_eq!(packet.key, "crucible:session");
    assert_eq!(packet.payload, Some(&bytes(5, 0x40)[..]));

    let fixture = fixture!("login_cookie_response_empty");
    let packet =
        SLoginCookieResponse::read(&mut body_of::<SLoginCookieResponse>(&fixture), &V).unwrap();
    assert_eq!(packet.payload, None);
}

#[test]
fn cookie_response_encodes_like_vanilla() {
    let with_payload = bytes(5, 0x40);
    let packet = SLoginCookieResponse {
        key: "crucible:session",
        payload: Some(&with_payload),
    };
    assert_eq!(encoded(&packet), fixture!("login_cookie_response"));
    let packet = SLoginCookieResponse {
        key: "crucible:session",
        payload: None,
    };
    assert_eq!(encoded(&packet), fixture!("login_cookie_response_empty"));
}

#[test]
fn cookie_response_rejects_malformed_input() {
    let key = string_body("crucible:session");
    let with_length = |length: &[u8], payload: usize| {
        let mut body = key.clone();
        body.push(1);
        body.extend_from_slice(length);
        body.extend(bytes(payload, 0));
        body
    };
    // 5120 bytes is vanilla's limit; 5121 is over, and a negative length is never valid.
    assert!(
        SLoginCookieResponse::read(&mut with_length(&[0x80, 0x28], 5120).as_slice(), &V).is_ok()
    );
    for length in [&[0x81, 0x28][..], &[0xff, 0xff, 0xff, 0xff, 0x0f][..]] {
        assert!(SLoginCookieResponse::read(&mut with_length(length, 5121).as_slice(), &V).is_err());
    }
    // Declares 10 bytes, supplies 3.
    assert!(SLoginCookieResponse::read(&mut with_length(&[10], 3).as_slice(), &V).is_err());
    // Missing payload flag.
    assert!(SLoginCookieResponse::read(&mut key.as_slice(), &V).is_err());
}

#[test]
fn plugin_response_decodes_vanilla_packets() {
    let fixture = fixture!("login_custom_query_answer");
    let packet =
        SLoginPluginResponse::read(&mut body_of::<SLoginPluginResponse>(&fixture), &V).unwrap();
    assert_eq!(packet.message_id.0, 7);
    assert_eq!(packet.data.as_deref(), Some(&[1, 2, 3, 4, 5][..]));

    let fixture = fixture!("login_custom_query_answer_empty");
    let packet =
        SLoginPluginResponse::read(&mut body_of::<SLoginPluginResponse>(&fixture), &V).unwrap();
    assert_eq!(packet.message_id.0, 7);
    assert!(packet.data.is_none());
}

#[test]
fn plugin_response_encodes_like_vanilla() {
    let packet = SLoginPluginResponse {
        message_id: VarInt(7),
        data: Some(vec![1, 2, 3, 4, 5].into_boxed_slice()),
    };
    assert_eq!(encoded(&packet), fixture!("login_custom_query_answer"));
    let packet = SLoginPluginResponse {
        message_id: VarInt(7),
        data: None,
    };
    assert_eq!(
        encoded(&packet),
        fixture!("login_custom_query_answer_empty")
    );
}

#[test]
fn plugin_response_rejects_malformed_input() {
    assert!(SLoginPluginResponse::read(&mut &[][..], &V).is_err());
    // Transaction id cut off mid-VarInt, and a data flag with no byte for it.
    assert!(SLoginPluginResponse::read(&mut &[0x80][..], &V).is_err());
    assert!(SLoginPluginResponse::read(&mut &[7][..], &V).is_err());
    // Vanilla accepts at most 1 MiB of data.
    let mut oversized = vec![7, 1];
    oversized.extend(bytes(1_048_576 + 1, 0));
    assert!(SLoginPluginResponse::read(&mut oversized.as_slice(), &V).is_err());
}

// ---- Login, clientbound --------------------------------------------------------------------

#[test]
fn encryption_request_encodes_like_vanilla() {
    let (key, token) = (bytes(162, 1), bytes(4, 0x10));
    for (name, authenticate) in [
        ("login_encryption_request", true),
        ("login_encryption_request_offline", false),
    ] {
        let packet = CEncryptionRequest::new(0, "", &key, &token, authenticate);
        let expected = match name {
            "login_encryption_request" => fixture!("login_encryption_request"),
            _ => fixture!("login_encryption_request_offline"),
        };
        assert_eq!(encoded(&packet), expected, "{name}");
    }
}

#[test]
fn encryption_request_decodes_vanilla_packet() {
    let fixture = fixture!("login_encryption_request");
    let mut body = body_of::<CEncryptionRequest>(&fixture);
    let packet = CEncryptionRequest::read(&mut body, &V).unwrap();
    assert_eq!(packet.server_id, "");
    assert_eq!(packet.public_key, &bytes(162, 1)[..]);
    assert_eq!(packet.verify_token, &bytes(4, 0x10)[..]);
    assert!(packet.should_authenticate);
}

#[test]
fn encryption_request_rejects_malformed_input() {
    let fixture = fixture!("login_encryption_request");
    let body = body_of::<CEncryptionRequest>(&fixture);
    for length in [0, 1, 2, 100, body.len() - 2, body.len() - 1] {
        assert!(
            CEncryptionRequest::read(&mut &body[..length], &V).is_err(),
            "{length}-byte prefix must not decode"
        );
    }
    // A server id above vanilla's 20 characters.
    let mut long_id = string_body(&"s".repeat(21));
    long_id.extend_from_slice(&[0, 0, 1]);
    assert!(CEncryptionRequest::read(&mut long_id.as_slice(), &V).is_err());
}

#[test]
fn set_compression_encodes_like_vanilla() {
    let packet = CSetCompression::new(VarInt(256));
    assert_eq!(encoded(&packet), fixture!("login_compression"));
}

#[test]
fn login_disconnect_encodes_like_vanilla() {
    let packet = CLoginDisconnect::new("\"You are not whitelisted\"".to_string());
    assert_eq!(encoded(&packet), fixture!("login_disconnect"));
}

fn game_profile(properties: &[Property], strict_error_handling: bool) -> Vec<u8> {
    let id = uuid();
    encoded(&CLoginSuccess::new(
        &id,
        "Notch",
        properties,
        strict_error_handling,
        Uuid::nil(),
        0,
    ))
}

#[test]
fn game_profile_encodes_like_vanilla() {
    let unsigned = Property {
        name: "textures".into(),
        value: "dGV4dHVyZXM=".into(),
        signature: None,
    };
    let signed = Property {
        signature: Some("c2lnbmF0dXJl".into()),
        ..unsigned.clone()
    };
    assert_eq!(
        game_profile(&[], true),
        fixture!("login_game_profile_no_properties")
    );
    assert_eq!(
        game_profile(&[unsigned], true),
        fixture!("login_game_profile_unsigned_property")
    );
    assert_eq!(
        game_profile(&[signed], true),
        fixture!("login_game_profile_signed_property")
    );
    assert_eq!(
        game_profile(&[], false),
        fixture!("login_game_profile_not_strict")
    );
}

#[test]
fn cookie_request_encodes_like_vanilla() {
    let key = "crucible:session".to_string();
    assert_eq!(
        encoded(&CLoginCookieRequest::new(&key)),
        fixture!("login_cookie_request")
    );
}

#[test]
fn plugin_request_encodes_like_vanilla() {
    let packet = CLoginPluginRequest::new(VarInt(7), "crucible:handshake", &[9, 8, 7]);
    assert_eq!(encoded(&packet), fixture!("login_custom_query"));
}

// ---- Framing with compression --------------------------------------------------------------

async fn read_frame(
    frame: &[u8],
    threshold: Option<usize>,
) -> Result<RawPacket, PacketDecodeError> {
    let mut decoder = TCPNetworkDecoder::new(frame);
    if let Some(threshold) = threshold {
        decoder.set_compression(threshold);
    }
    decoder.get_raw_packet().await
}

async fn write_frame(id_and_body: &[u8], threshold: Option<usize>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = TCPNetworkEncoder::new(&mut out);
    if let Some(threshold) = threshold {
        encoder.set_compression((threshold, 4));
    }
    encoder
        .write_packet(id_and_body.to_vec().into())
        .await
        .expect("frame encodes");
    out
}

#[tokio::test]
async fn compression_announcement_is_framed_without_compression() {
    // `ClientboundLoginCompressionPacket` is sent before compression starts.
    let frame = fixture!("framed_uncompressed_login_compression");
    let packet = read_frame(&frame, None).await.unwrap();
    assert_eq!(packet.id, CSetCompression::to_id(V));
    assert_eq!(
        write_frame(&fixture!("login_compression"), None).await,
        frame
    );
}

#[tokio::test]
async fn decodes_vanilla_frames_around_the_compression_threshold() {
    let below = read_frame(&fixture!("framed_compressed_threshold256_below"), Some(256))
        .await
        .unwrap();
    assert_eq!(below.id, CLoginSuccess::to_id(V));
    assert_eq!(
        below.payload,
        body_of::<CLoginSuccess>(&fixture!("login_game_profile_no_properties"))
    );

    let json = "\"".to_string() + &"x".repeat(600) + "\"";
    for frame in [
        fixture!("framed_compressed_threshold256_above"),
        fixture!("framed_compressed_threshold256_exactly_at"),
        fixture!("framed_compressed_threshold256_one_below"),
    ] {
        let packet = read_frame(&frame, Some(256)).await.unwrap();
        assert_eq!(packet.id, CLoginDisconnect::to_id(V));
        let mut body = packet.payload.as_ref();
        let text = body.get_str().unwrap();
        assert!(text.starts_with("\"xxx") && text.ends_with("xxx\""));
        assert!(body.is_empty());
        assert!(text.len() <= json.len());
    }
    let above = read_frame(&fixture!("framed_compressed_threshold256_above"), Some(256))
        .await
        .unwrap();
    let mut body = above.payload.as_ref();
    assert_eq!(&*body.get_str().unwrap(), json);

    // Threshold zero compresses even the smallest packet.
    let small = read_frame(&fixture!("framed_compressed_threshold0_small"), Some(0))
        .await
        .unwrap();
    assert_eq!(small.id, CLoginSuccess::to_id(V));
}

#[tokio::test]
async fn encoder_frames_like_vanilla_around_the_threshold() {
    // Below the threshold the frame is uncompressed (data length 0) and so byte-identical to
    // vanilla's. At or above it, zlib output may differ between implementations, so the frame
    // must instead be compressed and decode back to the same packet.
    let id_and_body = |name: &[u8]| name.to_vec();
    let small = id_and_body(&fixture!("login_game_profile_no_properties"));
    assert_eq!(
        write_frame(&small, Some(256)).await,
        fixture!("framed_compressed_threshold256_below")
    );
    let one_below = id_and_body(&{
        let json = format!("\"{}\"", "x".repeat(250));
        let mut packet = vec![0];
        packet.extend(string_body(&json));
        assert_eq!(packet.len(), 255);
        packet
    });
    assert_eq!(
        write_frame(&one_below, Some(256)).await,
        fixture!("framed_compressed_threshold256_one_below")
    );

    for json_len in [251, 600] {
        let json = format!("\"{}\"", "x".repeat(json_len));
        let mut packet = vec![0];
        packet.extend(string_body(&json));
        let frame = write_frame(&packet, Some(256)).await;
        let mut read = frame.as_slice();
        let _frame_length = read.get_var_int().unwrap();
        assert!(
            read.get_var_int().unwrap().0 > 0,
            "{} bytes must be compressed",
            packet.len()
        );
        let decoded = read_frame(&frame, Some(256)).await.unwrap();
        assert_eq!(decoded.id, 0);
        assert_eq!(decoded.payload.as_ref(), &packet[1..]);
    }
}

#[tokio::test]
async fn rejects_malformed_compressed_frames() {
    // Declares more decompressed data than the stream holds.
    let mut frame = fixture!("framed_compressed_threshold256_above");
    let (length, data_length) = (frame[0], frame[1]);
    assert_eq!((length, data_length), (0x15, 0xdd));
    frame[1] = 0xde; // data length 606 instead of 605
    assert!(read_frame(&frame, Some(256)).await.is_err());

    // Corrupt zlib stream.
    let mut frame = fixture!("framed_compressed_threshold256_above");
    let last = frame.len() - 1;
    frame[3] ^= 0xff;
    frame[last] ^= 0xff;
    assert!(read_frame(&frame, Some(256)).await.is_err());

    // An uncompressed frame above the threshold is a protocol violation.
    let body = bytes(300, 0);
    let mut frame = vec![0xad, 0x02, 0x00];
    frame.extend(&body);
    assert!(matches!(
        read_frame(&frame, Some(256)).await,
        Err(PacketDecodeError::NotCompressed)
    ));

    // Frame cut short of its declared length, and a negative frame length.
    let frame = fixture!("framed_compressed_threshold256_above");
    assert!(
        read_frame(&frame[..frame.len() - 3], Some(256))
            .await
            .is_err()
    );
    assert!(
        read_frame(&[0xff, 0xff, 0xff, 0xff, 0x0f], Some(256))
            .await
            .is_err()
    );
    assert!(read_frame(&[], Some(256)).await.is_err());
}
