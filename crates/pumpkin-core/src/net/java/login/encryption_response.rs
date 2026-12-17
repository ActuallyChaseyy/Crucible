#[allow(clippy::wildcard_imports)]
use super::*;
use pumpkin_util::version::JavaMinecraftVersion;
use tracing::warn;

impl PendingConnection {
    /// Checks the client's decrypted verify token against the one sent with the request.
    async fn verify_encryption_token(
        &mut self,
        server: &Server,
        token: &[u8],
    ) -> Result<(), EncryptionError> {
        let Some(expected) = self.verify_token.take() else {
            return Err(EncryptionError::NoPendingVerifyToken);
        };

        let decrypted = server.decrypt(token).await?;
        if decrypted.as_slice() == expected.as_slice() {
            Ok(())
        } else {
            Err(EncryptionError::VerifyTokenMismatch)
        }
    }

    async fn accept_shared_secret(
        &mut self,
        server: &Server,
        shared_secret: &[u8],
        verify_token: &[u8],
    ) -> Result<(StreamKeys, String), EncryptionError> {
        self.verify_encryption_token(server, verify_token).await?;
        let secret: [u8; 16] = server
            .decrypt(shared_secret)
            .await?
            .try_into()
            .map_err(|_| EncryptionError::SharedWrongLength)?;
        Ok((
            StreamKeys::from_shared_secret(secret),
            server.digest_secret(&secret),
        ))
    }

    fn accept_key_exchange(
        &mut self,
        client_key: &[u8],
        signature: &[u8],
        client_name: &str,
    ) -> Result<(StreamKeys, String), EncryptionError> {
        let exchange = self
            .session_key_exchange
            .take()
            .ok_or(EncryptionError::NoPendingKeyExchange)?;
        let keys = exchange.create_session_keys(client_key, client_name)?;
        if let Err(error) = keys.verify_integrity(signature) {
            warn!("Signature mismatch, potential tampering detected!");
            return Err(error);
        }
        Ok((
            keys.stream_keys(signature),
            keys.keys_authentication_digest()?,
        ))
    }

    pub async fn handle_encryption_response(
        &mut self,
        server: &Arc<Server>,
        encryption_response: SEncryptionResponse,
    ) -> Option<PacketHandlerResult> {
        debug!("Handling encryption");
        let profile_name = {
            let Some(profile) = self.gameprofile.as_ref() else {
                self.kick(TextComponent::text("No `GameProfile`")).await;
                return Some(PacketHandlerResult::Stop);
            };
            profile.name.clone()
        };

        let accepted = match &encryption_response {
            SEncryptionResponse::Rsa {
                shared_secret,
                verify_token,
            } => {
                self.accept_shared_secret(server, shared_secret, verify_token)
                    .await
            }
            SEncryptionResponse::KeyExchange {
                client_key,
                signature,
            } => self.accept_key_exchange(client_key, signature, &profile_name),
        };
        let (stream_keys, server_hash) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                debug!(
                    "Rejecting encryption response from '{}': {error}",
                    self.address
                );
                let reason = match error {
                    EncryptionError::NoPendingVerifyToken
                    | EncryptionError::VerifyTokenMismatch => {
                        "Failed to verify encryption token".to_owned()
                    }
                    EncryptionError::FailedDecrypt => "Failed to decrypt shared secret".to_owned(),
                    error => error.to_string(),
                };
                self.kick(TextComponent::text(reason)).await;
                return Some(PacketHandlerResult::Stop);
            }
        };

        if let Err(error) = self.set_encryption(&stream_keys).await {
            self.kick(TextComponent::text(error.to_string())).await;
            return Some(PacketHandlerResult::Stop);
        }

        if server.advanced_config.networking.java.online_mode {
            match self.authenticate(server, &server_hash, &profile_name).await {
                Ok(new_profile) => self.gameprofile = Some(new_profile),
                Err(error) => {
                    self.kick(match error {
                        AuthError::FailedResponse => TextComponent::translate_cross(
                            translation::java::MULTIPLAYER_DISCONNECT_AUTHSERVERS_DOWN,
                            translation::bedrock::DISCONNECT_LOGINFAILEDINFO_SERVERSUNAVAILABLE,
                            [],
                        ),
                        AuthError::UnverifiedUsername => TextComponent::translate_cross(
                            translation::java::MULTIPLAYER_DISCONNECT_UNVERIFIED_USERNAME,
                            translation::bedrock::DISCONNECT_LOGINFAILEDINFO_INVALIDSESSION,
                            [],
                        ),
                        e => TextComponent::text(e.to_string()),
                    })
                    .await;
                    return Some(PacketHandlerResult::Stop);
                }
            }
        }

        self.finish_encrypted_login(server).await
    }

    async fn finish_encrypted_login(
        &mut self,
        server: &Arc<Server>,
    ) -> Option<PacketHandlerResult> {
        let Some(profile) = self.gameprofile.clone() else {
            return Some(PacketHandlerResult::Stop);
        };

        if let Some(online_player) = &server.get_player_by_uuid(profile.id) {
            debug!(
                "Player (IP '{}', username '{}') tried to log in with the same UUID ('{}') as an online player (username '{}')",
                &self.address, &profile.name, &profile.id, &online_player.gameprofile.name
            );
            self.kick(TextComponent::translate_cross(
                translation::java::MULTIPLAYER_DISCONNECT_DUPLICATE_LOGIN,
                translation::bedrock::DISCONNECTIONSCREEN_LOGGEDINOTHERLOCATION,
                [],
            ))
            .await;
            return Some(PacketHandlerResult::Stop);
        }

        if let Some(online_player) = &server.get_player_by_name(&profile.name) {
            debug!(
                "A player (IP '{}', attempted username '{}') tried to log in with the same username as an online player (UUID '{}', username '{}')",
                &self.address, &profile.name, &profile.id, &online_player.gameprofile.name
            );
            self.kick(TextComponent::translate_cross(
                translation::java::MULTIPLAYER_DISCONNECT_DUPLICATE_LOGIN,
                translation::bedrock::DISCONNECTIONSCREEN_LOGGEDINOTHERLOCATION,
                [],
            ))
            .await;
            return Some(PacketHandlerResult::Stop);
        }

        self.finish_login(server, &profile).await
    }

    /// Fires the pre login event and sends the login success packet.
    pub(super) async fn finish_login(
        &mut self,
        server: &Arc<Server>,
        profile: &GameProfile,
    ) -> Option<PacketHandlerResult> {
        let mut pre_login_event =
            crate::plugin::api::events::player::async_player_pre_login::AsyncPlayerPreLoginEvent {
                player_name: profile.name.clone(),
                player_uuid: profile.id,
                ip_address: self.address,
                kick_message: TextComponent::text("Disconnected"),
                cancelled: false,
            };
        pre_login_event = server.plugin_manager.fire(server, pre_login_event).await;
        if pre_login_event.cancelled {
            self.kick(pre_login_event.kick_message).await;
            return Some(PacketHandlerResult::Stop);
        }

        let version = self.version.load();
        if let Some(compression) = self.requested_compression.take()
            && version >= JavaMinecraftVersion::V_1_8
        {
            self.send_packet_now(&CSetCompression::new(
                pumpkin_protocol::codec::var_int::VarInt(compression.threshold as i32),
            ))
            .await;
            self.set_compression(&compression);
        }

        let props = profile.properties.load();
        let packet = login_success(profile, &props, 0);
        self.send_packet_now(&packet).await;
        self.login_success_sent = true;
        // Clients before 1.20.2 have no configuration state and enter play right away.
        if self.version.load() < JavaMinecraftVersion::V_1_20_2 {
            self.connection_state.store(ConnectionState::Play);
            if let Some(reason) = crate::net::can_not_join(profile, &self.address, server).await {
                self.kick(reason).await;
                return Some(PacketHandlerResult::Stop);
            }
            return Some(PacketHandlerResult::ReadyToPlay(
                profile.clone(),
                self.config.clone().unwrap_or_default(),
            ));
        }
        None
    }

    /// Verifies the client with the session server and validates its profile.
    async fn authenticate(
        &self,
        server: &Server,
        hash: &str,
        username: &str,
    ) -> Result<GameProfile, AuthError> {
        let ip = self.address.ip();
        let mut profile = authentication::authenticate(
            username,
            hash,
            &ip,
            &server.advanced_config.networking.java.authentication,
        )
        .await?;

        if let Some(actions) = &profile.profile_actions {
            if server
                .advanced_config
                .networking
                .java
                .authentication
                .player_profile
                .allow_banned_players
            {
                for allowed in &server
                    .advanced_config
                    .networking
                    .java
                    .authentication
                    .player_profile
                    .allowed_actions
                {
                    if !actions.contains(allowed) {
                        return Err(AuthError::DisallowedAction);
                    }
                }
                if !actions.is_empty() {
                    return Err(AuthError::Banned);
                }
            } else if !actions.is_empty() {
                return Err(AuthError::Banned);
            }
        }
        authentication::retain_valid_textures(
            &mut profile,
            &server
                .advanced_config
                .networking
                .java
                .authentication
                .textures,
        );
        Ok(profile)
    }
}

/// Builds the packet that ends the login phase.
fn login_success<'a>(
    profile: &'a GameProfile,
    properties: &'a [pumpkin_protocol::Property],
    options: u8,
) -> CLoginSuccess<'a> {
    CLoginSuccess::new(
        &profile.id,
        &profile.name,
        properties,
        // Vanilla 1.21.1 always sends `strictErrorHandling = true`.
        true,
        uuid::Uuid::new_v4(),
        options,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use arc_swap::ArcSwap;
    use pumpkin_protocol::{ClientPacket, Property};
    use std::sync::Arc;

    /// Mojang's 1.21.1 encoding of the same profile; see the protocol crate's fixture README.
    const VANILLA_SIGNED_PROFILE: &str = include_str!(
        "../../../../../pumpkin-protocol/tests/fixtures/mc-1.21.1/login_game_profile_signed_property.hex"
    );

    #[test]
    fn login_success_matches_vanilla_1_21_1_bytes() {
        let profile = GameProfile {
            id: uuid::Uuid::parse_str("069a79f4-44e9-4726-a5be-fca90e38aaf5").unwrap(),
            name: "Notch".to_string(),
            properties: ArcSwap::new(Arc::new(vec![Property {
                name: "textures".into(),
                value: "dGV4dHVyZXM=".into(),
                signature: Some("c2lnbmF0dXJl".into()),
            }])),
            profile_actions: None,
        };
        let properties = profile.properties.load();
        let mut bytes = Vec::new();
        login_success(&profile, &properties, 0)
            .write_packet(&JavaMinecraftVersion::V_1_21, &mut bytes)
            .unwrap();
        let expected: Vec<u8> = VANILLA_SIGNED_PROFILE
            .trim()
            .as_bytes()
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect();
        assert_eq!(bytes, expected);
    }
}
