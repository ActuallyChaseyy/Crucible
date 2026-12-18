#[allow(clippy::wildcard_imports)]
use super::*;

impl PendingConnection {
    /// Sends the synced registries and tags, then finishes configuration.
    ///
    /// Only the server's own protocol is admitted, so nothing is translated for older clients.
    pub async fn handle_known_packs(&mut self, server: &Server) {
        let synced = server.datapack_manager.get_all_synced_registries();
        for reg in &synced {
            self.send_packet_now(&CRegistryData::new(&reg.registry_id, &reg.registry_entries))
                .await;
        }
        self.send_packet_now(&CUpdateTags::new(pumpkin_data::tag_767::NETWORK_TAGS))
            .await;
        self.send_packet_now(&CFinishConfig).await;
    }
}
