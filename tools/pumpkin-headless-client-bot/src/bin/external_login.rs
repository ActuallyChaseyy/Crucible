//! Drives the headless bot against an already-running external server and reports how far the
//! 1.21.1 login sequence gets: handshake, login, configuration, play login, position sync,
//! chunk batches, a short idle period, and disconnect.
//!
//! Usage: `external-login <host:port> [name] [idle_seconds]`
//!
//! This is observation tooling: it never starts a server and it does not fix protocol faults.

#[path = "../bot.rs"]
#[allow(
    dead_code,
    reason = "shares the in-process test bot; only the join path is used here"
)]
mod bot;

use std::{collections::BTreeMap, net::SocketAddr, process::ExitCode, time::Duration};

use pumpkin_data::packet::clientbound::play::{
    CHUNK_BATCH_FINISHED, CHUNK_BATCH_START, DISCONNECT, KEEP_ALIVE, LEVEL_CHUNK_WITH_LIGHT,
    PLAYER_POSITION, SET_CHUNK_CACHE_CENTER, SET_DEFAULT_SPAWN_POSITION,
};
use pumpkin_protocol::java::server::play::{SChunkBatch, SKeepAlive};
use tokio::time::{Instant, timeout};

#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "CLI observation tool outputs results to stdout/stderr"
)]
#[tokio::main]
async fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(addr) = args.next().and_then(|a| a.parse::<SocketAddr>().ok()) else {
        eprintln!("usage: external-login <host:port> [name] [idle_seconds]");
        return ExitCode::from(2);
    };
    let name = args.next().unwrap_or_else(|| "CrucibleBot".to_string());
    let idle: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(6);

    println!("[phase] connect+handshake+login+configuration+play-login+position-sync -> {addr}");
    let mut bot = match bot::HeadlessBot::connect_and_join(addr, &name).await {
        Ok(bot) => bot,
        Err(err) => {
            println!("[FAIL] join sequence: {err}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "[ok] reached play; position {:?} yaw {} pitch {}; teleport confirmed",
        bot.position, bot.yaw, bot.pitch
    );

    let mut counts: BTreeMap<i32, usize> = BTreeMap::new();
    let mut batches_finished = 0usize;
    let mut chunk_packets = 0usize;
    let end = Instant::now() + Duration::from_secs(idle);
    let mut failure = None;
    while Instant::now() < end {
        let pkt = match timeout(Duration::from_millis(500), bot.reader.get_raw_packet()).await {
            Err(_) => continue,
            Ok(Ok(pkt)) => pkt,
            Ok(Err(err)) => {
                failure = Some(format!("connection error while idling: {err}"));
                break;
            }
        };
        *counts.entry(pkt.id).or_default() += 1;
        if pkt.id == CHUNK_BATCH_FINISHED.0 {
            batches_finished += 1;
            if let Err(err) = bot
                .send_packet(&SChunkBatch {
                    chunks_per_tick: 9.0,
                })
                .await
            {
                failure = Some(err);
                break;
            }
        } else if pkt.id == LEVEL_CHUNK_WITH_LIGHT.0 {
            chunk_packets += 1;
        } else if pkt.id == KEEP_ALIVE.0 && pkt.payload.len() == 8 {
            let mut id = [0u8; 8];
            id.copy_from_slice(&pkt.payload[..8]);
            if let Err(err) = bot
                .send_packet(&SKeepAlive {
                    keep_alive_id: i64::from_be_bytes(id),
                })
                .await
            {
                failure = Some(err);
                break;
            }
        } else if pkt.id == DISCONNECT.0 {
            failure = Some(format!(
                "server sent play Disconnect: {}",
                String::from_utf8_lossy(&pkt.payload)
            ));
            break;
        }
    }

    let known = [
        (CHUNK_BATCH_START.0, "chunk_batch_start"),
        (CHUNK_BATCH_FINISHED.0, "chunk_batch_finished"),
        (LEVEL_CHUNK_WITH_LIGHT.0, "level_chunk_with_light"),
        (KEEP_ALIVE.0, "keep_alive"),
        (PLAYER_POSITION.0, "player_position"),
        (SET_CHUNK_CACHE_CENTER.0, "set_chunk_cache_center"),
        (SET_DEFAULT_SPAWN_POSITION.0, "set_default_spawn_position"),
        (DISCONNECT.0, "disconnect"),
    ];
    println!("[play] packets received after position sync, by clientbound play id:");
    for (id, count) in &counts {
        let label = known.iter().find(|(k, _)| k == id).map_or("", |(_, n)| *n);
        println!("  0x{id:02x} ({id}) {label}: {count}");
    }
    println!("[play] chunk packets: {chunk_packets}, batches finished: {batches_finished}");
    for (id, name) in known {
        if !counts.contains_key(&id) {
            println!("[note] never received {name} (0x{id:02x})");
        }
    }
    if let Some(msg) = failure {
        println!("[FAIL] {msg}");
        return ExitCode::FAILURE;
    }
    println!("[ok] idled {idle}s without disconnect; closing connection");
    ExitCode::SUCCESS
}
