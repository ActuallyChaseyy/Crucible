use std::io::Write;

use crate::VarInt;
use crate::codec::item_stack_seralizer::ItemStackSerializer;
use crate::{ClientPacket, WritingError, ser::NetworkWriteExt};

use pumpkin_data::packet::clientbound::play::CONTAINER_SET_SLOT;
use pumpkin_macros::java_packet;
use pumpkin_util::version::JavaMinecraftVersion;

/// Container id the client treats as "the item carried by the cursor".
const CURSOR_CONTAINER_ID: i8 = -1;

/// Sets the item on the player's cursor.
///
/// 1.21.1 has no dedicated packet: vanilla sends a `container_set_slot` packet with container id
/// `-1` and slot `-1`. The client ignores the state id for this container.
#[java_packet(CONTAINER_SET_SLOT)]
pub struct CSetCursorItem<'a> {
    pub stack: &'a ItemStackSerializer<'a>,
}

impl<'a> CSetCursorItem<'a> {
    #[must_use]
    pub const fn new(stack: &'a ItemStackSerializer<'a>) -> Self {
        Self { stack }
    }
}

impl ClientPacket for CSetCursorItem<'_> {
    fn write_packet_data(
        &self,
        mut write: impl Write,
        version: &JavaMinecraftVersion,
    ) -> Result<(), WritingError> {
        write.write_i8(CURSOR_CONTAINER_ID)?;
        write.write_var_int(&VarInt(0))?;
        write.write_i16_be(-1)?;
        self.stack.write_with_version(&mut write, version)
    }
}
