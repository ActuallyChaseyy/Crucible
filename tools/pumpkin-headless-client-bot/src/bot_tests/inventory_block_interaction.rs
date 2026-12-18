use std::{sync::Arc, time::Duration};

use pumpkin_core::{
    block::entities::{BlockEntity, chest::ChestBlockEntity},
    entity::{EntityBase, player::Player},
    server::Server,
    world::BlockFlags,
};
use pumpkin_data::{Block, item::Item, item_stack::ItemStack, packet::CURRENT_MC_VERSION};
use pumpkin_inventory::Inventory;
use pumpkin_protocol::{
    ServerPacket, VarInt,
    java::{
        client::play::{CBlockUpdate, COpenScreen, CSetContainerContent},
        server::play::{
            ItemStackOrHash, SClickSlot, SPlayerAction, SUseItemOn, SlotActionType, Status,
        },
    },
    packet::MultiVersionJavaPacket,
    ser::NetworkReadExt,
};
use pumpkin_util::{
    GameMode,
    math::{position::BlockPos, vector3::Vector3},
    permission::PermissionLvl,
};
use tokio::time::timeout;

use crate::bot::{HeadlessBot, MAX_POLL_TICKS};

pub async fn run_inventory_block_interaction_tests(
    server: &Arc<Server>,
    bot: &mut HeadlessBot,
    second_bot: &mut HeadlessBot,
    summary_lines: &mut Vec<String>,
) -> Result<(), String> {
    let player = server
        .get_player_by_name(&bot.name)
        .ok_or("Missing inventory interaction test player")?;
    let world = player.world();
    player.gamemode.store(GameMode::Survival);
    // Preserve survival behavior while bypassing spawn protection in the scratch world.
    player.permission_lvl.store(PermissionLvl::Four);
    player.set_client_loaded(true);
    let player_chunk = player.get_entity().chunk_pos.load();
    world.level.get_or_fetch_chunk(player_chunk, |_| ()).await;

    let position = player.get_entity().pos.load();
    let player_block_x = position.x.floor() as i32;
    let player_block_z = position.z.floor() as i32;
    let interaction_position = Vector3::new(
        f64::from(player_block_x) + 0.5,
        position.y,
        f64::from(player_block_z) + 0.5,
    );
    bot.move_to(interaction_position, true).await?;
    wait_for_player_position(server, &player, interaction_position).await?;

    let neighbor_x = player_block_x + 1;
    let block_x = if player_block_x.div_euclid(16) == neighbor_x.div_euclid(16) {
        neighbor_x
    } else {
        player_block_x - 1
    };
    let block = BlockPos::new(block_x, position.y.floor() as i32 + 2, player_block_z);
    let interaction_position =
        Vector3::new(block.0.x as f64 - 0.5, position.y, block.0.z as f64 + 0.5);
    bot.move_to(interaction_position, true).await?;
    wait_for_player_position(server, &player, interaction_position).await?;

    let support = BlockPos::new(block.0.x, block.0.y - 1, block.0.z);
    world.set_block_state(&block, Block::AIR.default_state.id, BlockFlags::NOTIFY_ALL);
    world.set_block_state(
        &support,
        Block::STONE.default_state.id,
        BlockFlags::NOTIFY_ALL,
    );
    player
        .inventory()
        .set_stack(0, ItemStack::new(2, &Item::DIRT));

    bot.send_packet(&SUseItemOn {
        hand: VarInt(0),
        position: support,
        face: VarInt(1),
        cursor_pos: Vector3::new(0.5, 0.5, 0.5),
        inside_block: false,
        is_against_world_border: false,
        sequence: VarInt(1),
    })
    .await?;
    wait_for_block_state(server, &world, block, &Block::DIRT)
        .await
        .map_err(|err| {
            let held = player.inventory().held_item();
            format!(
                "{err}; held {} x{}, support={}, in_range={}, spawn_protected={}",
                held.item.registry_key,
                held.item_count,
                world.get_block(&support).name,
                player.can_interact_with_block_at(&support, 1.0),
                world.is_in_spawn_protection(&player, &block),
            )
        })?;
    wait_for_block_update(
        server,
        second_bot,
        block,
        Block::DIRT.default_state.id.as_u16(),
    )
    .await?;
    if player.inventory().get_stack(0).item_count != 1 {
        return Err("block interaction: placement did not consume one dirt".into());
    }

    bot.send_packet(&SPlayerAction {
        status: VarInt(Status::StartedDigging as i32),
        position: block,
        face: 1,
        sequence: VarInt(2),
    })
    .await?;
    tick(server, 20).await;
    bot.send_packet(&SPlayerAction {
        status: VarInt(Status::FinishedDigging as i32),
        position: block,
        face: 1,
        sequence: VarInt(3),
    })
    .await?;
    wait_for_block_state(server, &world, block, &Block::AIR).await?;
    wait_for_block_update(
        server,
        second_bot,
        block,
        Block::AIR.default_state.id.as_u16(),
    )
    .await?;

    let pickup_position = Vector3::new(
        block.0.x as f64 + 0.5,
        block.0.y as f64,
        block.0.z as f64 + 0.5,
    );
    bot.move_to(pickup_position, true).await?;
    wait_for_player_position(server, &player, pickup_position).await?;
    wait_for_inventory_count(server, &player, &Item::DIRT, 2).await?;

    let chest_position = block;
    world.set_block_state(
        &chest_position,
        Block::CHEST.default_state.id,
        BlockFlags::NOTIFY_ALL,
    );
    let chest_entity = world
        .get_block_entity(&chest_position)
        .ok_or("container interaction: chest block entity was not created")?;
    if chest_entity
        .as_any()
        .downcast_ref::<ChestBlockEntity>()
        .is_none()
    {
        return Err("container interaction: chest has the wrong block entity".into());
    }
    player
        .inventory()
        .set_stack(1, ItemStack::new(5, &Item::STONE));
    player.set_client_loaded(true);

    bot.send_packet(&SUseItemOn {
        hand: VarInt(0),
        position: chest_position,
        face: VarInt(1),
        cursor_pos: Vector3::new(0.5, 0.5, 0.5),
        inside_block: false,
        is_against_world_border: false,
        sequence: VarInt(4),
    })
    .await?;
    let open_screen = wait_for_packet(server, bot, COpenScreen::to_id(CURRENT_MC_VERSION)).await?;
    let mut payload = &open_screen.payload[..];
    let sync_id = payload
        .get_var_int()
        .map_err(|err| format!("container interaction: invalid open-screen packet: {err}"))?;
    let content =
        wait_for_packet(server, bot, CSetContainerContent::to_id(CURRENT_MC_VERSION)).await?;
    let mut payload = &content.payload[..];
    let content = CSetContainerContent::read(&mut payload, &CURRENT_MC_VERSION)
        .map_err(|err| format!("container interaction: invalid initial content: {err}"))?;
    if content.window_id != sync_id {
        return Err("container interaction: content was sent for a different screen".into());
    }

    let moved_stack = ItemStack::new(5, &Item::STONE);
    bot.send_packet(&SClickSlot {
        sync_id,
        revision: content.state_id,
        slot: 55,
        button: SClickSlot::BUTTON_LEFT,
        mode: SlotActionType::QuickMove,
        length_of_array: VarInt(2),
        array_of_changed_slots: vec![
            (0, ItemStackOrHash::Stack(moved_stack)),
            (55, ItemStackOrHash::Stack(ItemStack::EMPTY.clone())),
        ],
        carried_item: ItemStackOrHash::Stack(ItemStack::EMPTY.clone()),
    })
    .await?;
    wait_for_chest_transfer(server, &chest_entity, &player).await?;

    summary_lines.push(
        "[PASS] bot:767_block_place_break_pickup_and_chest_transfer_visible_to_second_player"
            .to_string(),
    );
    Ok(())
}

async fn wait_for_packet(
    server: &Arc<Server>,
    bot: &mut HeadlessBot,
    packet_id: i32,
) -> Result<pumpkin_protocol::RawPacket, String> {
    for _ in 0..MAX_POLL_TICKS {
        server.tick();
        if let Ok(packet) = timeout(Duration::from_millis(5), bot.reader.get_raw_packet()).await {
            let packet = packet.map_err(|err| format!("{}: {err}", bot.name))?;
            if packet.id == packet_id {
                return Ok(packet);
            }
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    Err(format!(
        "{}: timed out waiting for packet id {packet_id}",
        bot.name
    ))
}

async fn wait_for_block_state(
    server: &Arc<Server>,
    world: &pumpkin_core::world::World,
    position: BlockPos,
    expected: &'static Block,
) -> Result<(), String> {
    for _ in 0..MAX_POLL_TICKS {
        server.tick();
        if Block::from_state_id(world.get_block_state(&position).id) == expected {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    Err(format!(
        "block interaction: {:?} did not become {}; current state id {}",
        position,
        expected.name,
        world.get_block_state(&position).id.as_u16()
    ))
}

async fn wait_for_block_update(
    server: &Arc<Server>,
    bot: &mut HeadlessBot,
    expected_position: BlockPos,
    expected_state: u16,
) -> Result<(), String> {
    let packet_id = CBlockUpdate::to_id(CURRENT_MC_VERSION);
    for _ in 0..MAX_POLL_TICKS {
        server.tick();
        if let Ok(packet) = timeout(Duration::from_millis(5), bot.reader.get_raw_packet()).await {
            let packet = packet.map_err(|err| format!("{}: {err}", bot.name))?;
            if packet.id == packet_id {
                let mut payload = &packet.payload[..];
                let position = payload
                    .get_block_pos(&CURRENT_MC_VERSION)
                    .map_err(|err| format!("block interaction: invalid block update: {err}"))?;
                let state = payload
                    .get_var_int()
                    .map_err(|err| format!("block interaction: invalid block update: {err}"))?;
                if position == expected_position && state.0 == i32::from(expected_state) {
                    return Ok(());
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    Err(format!(
        "{}: did not receive block update for {:?} with state {expected_state}",
        bot.name, expected_position
    ))
}

async fn wait_for_player_position(
    server: &Arc<Server>,
    player: &Player,
    expected: Vector3<f64>,
) -> Result<(), String> {
    for _ in 0..MAX_POLL_TICKS {
        server.tick();
        let position = player.get_entity().pos.load();
        if (position.x - expected.x).abs() < 0.01
            && (position.y - expected.y).abs() < 0.01
            && (position.z - expected.z).abs() < 0.01
        {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    Err("block interaction: player did not move to the dropped item".into())
}

async fn wait_for_inventory_count(
    server: &Arc<Server>,
    player: &Player,
    item: &'static Item,
    count: u8,
) -> Result<(), String> {
    for _ in 0..MAX_POLL_TICKS {
        server.tick();
        let stack = player.inventory().get_stack(0);
        if stack.item == item && stack.item_count == count {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let actual = player.inventory().get_stack(0).item_count;
    Err(format!(
        "pickup: expected {count} {}, got {actual}",
        item.registry_key
    ))
}

async fn wait_for_chest_transfer(
    server: &Arc<Server>,
    chest_entity: &Arc<dyn BlockEntity>,
    player: &Player,
) -> Result<(), String> {
    let chest = chest_entity
        .as_any()
        .downcast_ref::<ChestBlockEntity>()
        .ok_or("container interaction: chest block entity changed type")?;
    for _ in 0..MAX_POLL_TICKS {
        server.tick();
        let stack = chest.get_stack(0);
        if stack.item == &Item::STONE
            && stack.item_count == 5
            && player.inventory().get_stack(1).is_empty()
        {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    Err("container interaction: quick-move did not transfer the stone stack".into())
}

async fn tick(server: &Arc<Server>, count: usize) {
    for _ in 0..count {
        server.tick();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
