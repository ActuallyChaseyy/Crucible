use std::io::Write;

use crate::VarInt;
use crate::codec::item_stack_seralizer::ItemStackSerializer;
use crate::{ClientPacket, WritingError, ser::NetworkWriteExt};

use pumpkin_data::packet::clientbound::play::CONTAINER_SET_SLOT;
use pumpkin_macros::java_packet;
use pumpkin_util::version::JavaMinecraftVersion;

/// Container id the client treats as "the player's own inventory, whatever menu is open".
const PLAYER_INVENTORY_CONTAINER_ID: i8 = -2;

/// Sets one slot of the player's own inventory.
///
/// 1.21.1 has no dedicated packet: vanilla sends a `container_set_slot` packet with container id
/// `-2` and the inventory slot index. The client ignores the state id for this container.
#[java_packet(CONTAINER_SET_SLOT)]
pub struct CSetPlayerInventory<'a> {
    pub slot: VarInt,
    pub item: &'a ItemStackSerializer<'a>,
}

impl<'a> CSetPlayerInventory<'a> {
    #[must_use]
    pub const fn new(slot: VarInt, item: &'a ItemStackSerializer<'a>) -> Self {
        Self { slot, item }
    }
}

impl ClientPacket for CSetPlayerInventory<'_> {
    fn write_packet_data(
        &self,
        mut write: impl Write,
        version: &JavaMinecraftVersion,
    ) -> Result<(), WritingError> {
        write.write_i8(PLAYER_INVENTORY_CONTAINER_ID)?;
        write.write_var_int(&VarInt(0))?;
        write.write_i16_be(self.slot.0 as i16)?;
        self.item.write_with_version(&mut write, version)
    }
}
