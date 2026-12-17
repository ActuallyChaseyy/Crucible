use pumpkin_data::{packet::CURRENT_MC_VERSION, translation};
use pumpkin_protocol::{ConnectionState, java::server::handshake::SHandShake};
use pumpkin_util::{text::TextComponent, version::JavaMinecraftVersion};
use tracing::debug;

use crate::{net::java::pending::PendingConnection, server::Server};
use std::sync::Arc;

/// Protocol of 1.16.5, the last release vanilla reports as an outdated client.
const OUTDATED_CLIENT_PROTOCOL: u32 = 754;

impl PendingConnection {
    pub async fn handle_handshake(&mut self, server: &Arc<Server>, handshake: SHandShake) {
        let version = handshake.protocol_version.0 as u32;
        self.server_address = handshake.server_address.to_string();
        self.version
            .store(JavaMinecraftVersion::from_protocol(version));

        debug!("Handshake: next state is {:?}", &handshake.next_state);
        self.connection_state.store(handshake.next_state);
        if handshake.next_state == ConnectionState::Transfer
            && !server.basic_config.accepts_transfers
        {
            self.kick(TextComponent::translate_cross(
                translation::java::MULTIPLAYER_DISCONNECT_TRANSFERS_DISABLED,
                translation::java::MULTIPLAYER_DISCONNECT_TRANSFERS_DISABLED,
                [],
            ))
            .await;
            return;
        }
        if self.connection_state.load() != ConnectionState::Status {
            // Only the server's own protocol is admitted. Like vanilla, clients below
            // `OUTDATED_CLIENT_PROTOCOL` are told they are outdated and any other mismatch is
            // reported as incompatible.
            let protocol = version;
            if protocol == CURRENT_MC_VERSION.protocol_version() as u32 {
                return;
            }
            if protocol < OUTDATED_CLIENT_PROTOCOL {
                self.kick(TextComponent::translate_cross(
                    translation::java::MULTIPLAYER_DISCONNECT_OUTDATED_CLIENT,
                    translation::bedrock::DISCONNECTIONSCREEN_OUTDATEDCLIENT,
                    [TextComponent::text(CURRENT_MC_VERSION.to_string())],
                ))
                .await;
            } else {
                self.kick(TextComponent::translate(
                    translation::java::MULTIPLAYER_DISCONNECT_INCOMPATIBLE,
                    [TextComponent::text(CURRENT_MC_VERSION.to_string())],
                ))
                .await;
            }
        }
    }
}
