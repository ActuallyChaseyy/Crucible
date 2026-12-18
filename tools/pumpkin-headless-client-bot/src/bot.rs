use std::{io::Cursor, net::SocketAddr, time::Duration};

use bytes::Bytes;
use pumpkin_core::net::java::{JavaReadHalf, JavaWriteHalf};
use pumpkin_data::packet::CURRENT_MC_VERSION;
use pumpkin_nbt::{
    Nbt,
    deserializer::{NbtReadHelper, NbtReadHelperJava, NbtStreamReader},
};
use pumpkin_protocol::java::client::play::LightData;
use pumpkin_protocol::{
    ClientPacket, ConnectionState, RawPacket, ServerPacket,
    codec::var_int::VarInt,
    java::{
        client::{
            config::{
                CConfigServerLinks, CFeatureFlags, CFinishConfig, CKnownPacks, CPluginMessage,
                CRegistryData, CUpdateTags,
            },
            login::{CLoginSuccess, CSetCompression},
            play::{CChunkBatchEnd, CChunkBatchStart, CChunkData, CLogin, CPlayerPosition},
        },
        packet_decoder::TCPNetworkDecoder,
        packet_encoder::TCPNetworkEncoder,
        server::{
            config::{SAcknowledgeFinishConfig, SClientInformationConfig, SKnownPacks},
            handshake::SHandShake,
            login::{SLoginAcknowledged, SLoginStart},
            play::{SChunkBatch, SConfirmTeleport, SPlayerPosition},
        },
    },
    packet::MultiVersionJavaPacket,
    ser::{NetworkReadExt, NetworkReadSliceExt, NetworkWriteExt},
};
use pumpkin_util::math::vector3::Vector3;
use tokio::{
    io::{AsyncWrite, BufReader, BufWriter},
    net::TcpStream,
    time::timeout,
};
use uuid::Uuid;

pub const PACKET_TIMEOUT: Duration = Duration::from_secs(60);
pub const MAX_POLL_TICKS: usize = 500;

pub struct HeadlessBot {
    pub name: String,
    pub reader: TCPNetworkDecoder<BufReader<JavaReadHalf>>,
    pub writer: TCPNetworkEncoder<BufWriter<JavaWriteHalf>>,
    pub position: Vector3<f64>,
    pub yaw: f32,
    pub pitch: f32,
    pub chunks_seen: usize,
    pub chunk_sections_verified: usize,
    pub chunk_batch_acks: usize,
}

impl HeadlessBot {
    pub async fn send_packet<P: ClientPacket + MultiVersionJavaPacket>(
        &mut self,
        packet: &P,
    ) -> Result<(), String> {
        send_framed_packet(&mut self.writer, packet).await
    }

    pub async fn next_packet(&mut self) -> Result<RawPacket, String> {
        match timeout(PACKET_TIMEOUT, self.reader.get_raw_packet()).await {
            Ok(Ok(packet)) => Ok(packet),
            Ok(Err(err)) => Err(format!("Bot '{}' packet decode error: {err}", self.name)),
            Err(_) => Err(format!(
                "Bot '{}' timed out waiting for packet from server",
                self.name
            )),
        }
    }

    pub async fn connect_and_join(addr: SocketAddr, name: &str) -> Result<Self, String> {
        let stream = TcpStream::connect(addr)
            .await
            .map_err(|err| format!("Bot '{name}' failed to connect to {addr}: {err}"))?;
        let _ = stream.set_nodelay(true);
        let (read_half, write_half) = stream.into_split();
        Self::join(Box::new(read_half), Box::new(write_half), addr.port(), name).await
    }

    #[expect(
        clippy::too_many_lines,
        reason = "The headless handshake and play transition are one wire-level scenario"
    )]
    pub async fn join(
        read_half: JavaReadHalf,
        write_half: JavaWriteHalf,
        port: u16,
        name: &str,
    ) -> Result<Self, String> {
        let mut bot = Self {
            name: name.to_string(),
            reader: TCPNetworkDecoder::new(BufReader::new(read_half)),
            writer: TCPNetworkEncoder::new(BufWriter::new(write_half)),
            position: Vector3::new(0.0, 0.0, 0.0),
            yaw: 0.0,
            pitch: 0.0,
            chunks_seen: 0,
            chunk_sections_verified: 0,
            chunk_batch_acks: 0,
        };

        // 1. Handshake -> Login
        bot.send_packet(&SHandShake {
            protocol_version: VarInt(CURRENT_MC_VERSION.protocol_version()),
            server_address: "127.0.0.1".into(),
            server_port: port,
            next_state: ConnectionState::Login,
        })
        .await?;

        bot.send_packet(&SLoginStart {
            name: name.into(),
            uuid: Uuid::new_v4(),
        })
        .await?;

        let login_success_id = CLoginSuccess::to_id(CURRENT_MC_VERSION);
        let compression_id = CSetCompression::to_id(CURRENT_MC_VERSION);
        loop {
            let pkt = bot.next_packet().await?;
            if pkt.id == compression_id {
                let mut payload = &pkt.payload[..];
                let compression = CSetCompression::read(&mut payload, &CURRENT_MC_VERSION)
                    .map_err(|err| format!("Failed to read compression threshold: {err}"))?;
                let threshold = usize::try_from(compression.threshold.0)
                    .map_err(|_| "Server sent a negative compression threshold".to_string())?;
                bot.reader.set_compression(threshold);
                bot.writer.set_compression((threshold, 4));
            } else if pkt.id == login_success_id {
                break;
            }
        }

        bot.send_packet(&SLoginAcknowledged).await?;

        // 2. Configuration state
        bot.send_packet(&SClientInformationConfig {
            locale: "en_us",
            view_distance: 4,
            chat_mode: VarInt(0),
            chat_colors: true,
            skin_parts: 0x7F,
            main_hand: VarInt(1),
            text_filtering: false,
            server_listing: true,
        })
        .await?;

        let known_packs_id = CKnownPacks::to_id(CURRENT_MC_VERSION);
        let finish_config_id = CFinishConfig::to_id(CURRENT_MC_VERSION);
        let config_plugin_message_id = CPluginMessage::to_id(CURRENT_MC_VERSION);
        let config_server_links_id = CConfigServerLinks::to_id(CURRENT_MC_VERSION);
        let config_feature_flags_id = CFeatureFlags::to_id(CURRENT_MC_VERSION);
        let registry_data_id = CRegistryData::to_id(CURRENT_MC_VERSION);
        let update_tags_id = CUpdateTags::to_id(CURRENT_MC_VERSION);
        let mut config_packet_ids = Vec::new();
        let mut registry_count = 0usize;
        let mut registry_entries = 0usize;
        loop {
            let pkt = bot.next_packet().await?;
            config_packet_ids.push(pkt.id);
            if pkt.id == known_packs_id {
                bot.send_packet(&SKnownPacks {
                    known_packs: Vec::new(),
                })
                .await?;
            } else if pkt.id == registry_data_id {
                let mut payload = &pkt.payload[..];
                let _registry_id = payload
                    .get_str_borrowed()
                    .map_err(|err| format!("Failed to read registry id: {err}"))?;
                let entries = payload
                    .get_var_int()
                    .map_err(|err| format!("Failed to read registry entry count: {err}"))?;
                let entries = usize::try_from(entries.0)
                    .map_err(|_| "Server sent a negative registry entry count".to_string())?;
                registry_count += 1;
                registry_entries += entries;
            } else if pkt.id == finish_config_id {
                let mut expected_config_packet_ids = vec![
                    config_plugin_message_id,
                    config_server_links_id,
                    config_feature_flags_id,
                    known_packs_id,
                ];
                expected_config_packet_ids.extend(std::iter::repeat_n(registry_data_id, 11));
                expected_config_packet_ids.extend([update_tags_id, finish_config_id]);
                if config_packet_ids != expected_config_packet_ids {
                    return Err(format!(
                        "Unexpected configuration packet order: {config_packet_ids:?}"
                    ));
                }
                if registry_entries != 313 || registry_count != 11 {
                    return Err(format!(
                        "Expected 11 registries / 313 entries, got {registry_count} / {registry_entries}"
                    ));
                }
                bot.send_packet(&SAcknowledgeFinishConfig).await?;
                break;
            }
        }

        // 3. Play state: wait for CLogin and initial CPlayerPosition synchronize packet
        let play_login_id = CLogin::to_id(CURRENT_MC_VERSION);
        let player_pos_id = CPlayerPosition::to_id(CURRENT_MC_VERSION);
        let mut saw_play_login = false;
        let mut saw_initial_pos = false;

        while !(saw_play_login
            && saw_initial_pos
            && bot.chunks_seen > 0
            && bot.chunk_batch_acks > 0)
        {
            let pkt = bot.next_packet().await?;
            if pkt.id == play_login_id {
                saw_play_login = true;
            } else if pkt.id == player_pos_id {
                let mut slice = &pkt.payload[..];
                let pos_pkt = CPlayerPosition::read(&mut slice, &CURRENT_MC_VERSION)
                    .map_err(|err| format!("Failed to read CPlayerPosition: {err}"))?;
                bot.position = pos_pkt.position;
                bot.yaw = pos_pkt.yaw;
                bot.pitch = pos_pkt.pitch;

                bot.send_packet(&SConfirmTeleport {
                    teleport_id: pos_pkt.teleport_id,
                    position: pos_pkt.position,
                    yaw: pos_pkt.yaw,
                    pitch: pos_pkt.pitch,
                })
                .await?;
                saw_initial_pos = true;
            } else if pkt.id == CChunkBatchStart::to_id(CURRENT_MC_VERSION) {
                // The start packet has no payload. It is still checked so a chunk cannot be
                // mistaken for an unrelated play packet in this fixture.
            } else if pkt.id == CChunkData::to_id(CURRENT_MC_VERSION) {
                let sections = verify_chunk_packet(&pkt.payload, Some((2, 7)))?;
                bot.chunks_seen += 1;
                bot.chunk_sections_verified += sections;
            } else if pkt.id == CChunkBatchEnd::to_id(CURRENT_MC_VERSION) {
                let mut payload = &pkt.payload[..];
                let _count = payload
                    .get_var_int()
                    .map_err(|err| format!("Invalid chunk batch end: {err}"))?;
                bot.send_packet(&SChunkBatch {
                    chunks_per_tick: 20.0,
                })
                .await?;
                bot.chunk_batch_acks += 1;
            }
        }

        Ok(bot)
    }

    pub async fn move_to(&mut self, position: Vector3<f64>, on_ground: bool) -> Result<(), String> {
        self.position = position;
        self.send_packet(&SPlayerPosition {
            position,
            collision: u8::from(on_ground),
        })
        .await
    }
}

const OVERWORLD_SECTION_COUNT_1_21_1: usize = 24;

pub(super) fn verify_chunk_packet(
    payload: &[u8],
    expected_coordinates: Option<(i32, i32)>,
) -> Result<usize, String> {
    let mut input = payload;
    let chunk_x = input
        .get_i32_be()
        .map_err(|err| format!("Invalid chunk x: {err}"))?;
    let chunk_z = input
        .get_i32_be()
        .map_err(|err| format!("Invalid chunk z: {err}"))?;
    if expected_coordinates.is_some_and(|expected| (chunk_x, chunk_z) != expected) {
        return Err(format!(
            "Unexpected chunk coordinates ({chunk_x}, {chunk_z}); expected {expected_coordinates:?}"
        ));
    }

    let mut nbt_reader = NbtReadHelperJava::new(NbtStreamReader(Cursor::new(input)));
    let heightmaps = Nbt::read_unnamed(&mut nbt_reader)
        .map_err(|err| format!("Invalid 1.21.1 heightmap compound: {err}"))?;
    let consumed = nbt_reader.reader().0.position() as usize;
    input = &input[consumed..];
    for name in [
        "WORLD_SURFACE",
        "MOTION_BLOCKING",
        "MOTION_BLOCKING_NO_LEAVES",
    ] {
        let Some(pumpkin_nbt::tag::NbtTag::LongArray(values)) =
            heightmaps.root_tag.child_tags.get(name)
        else {
            return Err(format!("Heightmap is missing {name}"));
        };
        if values.len() != 37 {
            return Err(format!(
                "Heightmap {name} has {} longs, expected 37",
                values.len()
            ));
        }
    }

    let section_data_len = input
        .get_var_int()
        .map_err(|err| format!("Invalid chunk section length: {err}"))?
        .0;
    if section_data_len < 0 || input.len() < section_data_len as usize {
        return Err("Chunk section data is truncated".into());
    }
    let mut sections = &input[..section_data_len as usize];
    input = &input[section_data_len as usize..];
    for section_index in 0..OVERWORLD_SECTION_COUNT_1_21_1 {
        let _non_air = sections
            .get_i16_be()
            .map_err(|err| format!("Invalid section non-air count: {err}"))?;
        read_palette(&mut sections, 4096, 8)
            .map_err(|err| format!("section {section_index} blocks: {err}"))?;
        read_palette(&mut sections, 64, 3)
            .map_err(|err| format!("section {section_index} biomes: {err}"))?;
    }
    if !sections.is_empty() {
        return Err(format!(
            "Chunk section payload has {} trailing bytes",
            sections.len()
        ));
    }

    let block_entity_count = input
        .get_var_int()
        .map_err(|err| format!("Invalid block entity count: {err}"))?
        .0;
    if block_entity_count < 0 {
        return Err("Negative block entity count".into());
    }
    for _ in 0..block_entity_count {
        input
            .get_u8()
            .map_err(|err| format!("Invalid block entity position: {err}"))?;
        input
            .get_i16_be()
            .map_err(|err| format!("Invalid block entity y: {err}"))?;
        input
            .get_var_int()
            .map_err(|err| format!("Invalid block entity type: {err}"))?;
        let mut reader = NbtReadHelperJava::new(NbtStreamReader(Cursor::new(input)));
        Nbt::read_unnamed(&mut reader).map_err(|err| format!("Invalid block entity NBT: {err}"))?;
        let consumed = reader.reader().0.position() as usize;
        input = &input[consumed..];
    }

    let light = LightData::read(&mut input, &CURRENT_MC_VERSION)
        .map_err(|err| format!("Invalid chunk light data: {err}"))?;
    for (kind, arrays) in [
        ("sky", &light.sky_light_arrays),
        ("block", &light.block_light_arrays),
    ] {
        if arrays.iter().any(|array| array.len() != 2048) {
            return Err(format!(
                "{kind} light contains an array with a non-2048 length"
            ));
        }
    }
    if !input.is_empty() {
        return Err(format!("Chunk packet has {} trailing bytes", input.len()));
    }
    Ok(OVERWORLD_SECTION_COUNT_1_21_1)
}

fn read_palette(input: &mut &[u8], entries: usize, indirect_max_bits: u8) -> Result<(), String> {
    let bits = input
        .get_u8()
        .map_err(|err| format!("Invalid palette bits: {err}"))?;
    if bits == 0 {
        input
            .get_var_int()
            .map_err(|err| format!("Invalid single-value palette: {err}"))?;
    } else if bits <= indirect_max_bits {
        let palette_len = input
            .get_var_int()
            .map_err(|err| format!("Invalid palette length: {err}"))?
            .0;
        if palette_len <= 0 || palette_len > 4096 {
            return Err(format!("Invalid palette length {palette_len}"));
        }
        for _ in 0..palette_len {
            input
                .get_var_int()
                .map_err(|err| format!("Invalid palette value: {err}"))?;
        }
    }
    if bits > 64 {
        return Err(format!(
            "Invalid palette bits per entry {bits}, {} bytes remain",
            input.len()
        ));
    }
    let long_count = input
        .get_var_int()
        .map_err(|err| format!("Invalid packed palette length: {err}"))?
        .0;
    if long_count < 0 {
        return Err(format!("Invalid packed palette length {long_count}"));
    }
    let expected_long_count = if bits == 0 {
        0
    } else {
        entries.div_ceil(64 / usize::from(bits))
    };
    if long_count as usize != expected_long_count {
        return Err(format!(
            "Packed palette has {long_count} longs, expected {expected_long_count}"
        ));
    }
    for _ in 0..long_count {
        input
            .get_i64_be()
            .map_err(|err| format!("Invalid packed palette data: {err}"))?;
    }
    Ok(())
}

pub async fn send_framed_packet<P: ClientPacket + MultiVersionJavaPacket, W: AsyncWrite + Unpin>(
    writer: &mut TCPNetworkEncoder<BufWriter<W>>,
    packet: &P,
) -> Result<(), String> {
    let packet_id = P::to_id(CURRENT_MC_VERSION);
    let mut buf = Vec::new();
    buf.write_var_int(&VarInt(packet_id))
        .map_err(|err| format!("Failed to write packet id {packet_id}: {err:?}"))?;
    packet
        .write_packet_data(&mut buf, &CURRENT_MC_VERSION)
        .map_err(|err| format!("Failed to serialize packet {packet_id}: {err:?}"))?;
    writer
        .write_packet(Bytes::from(buf))
        .await
        .map_err(|err| format!("Failed to write packet to socket: {err}"))?;
    writer
        .flush()
        .await
        .map_err(|err| format!("Failed to flush socket: {err}"))
}
