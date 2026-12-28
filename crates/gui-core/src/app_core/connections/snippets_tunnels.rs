use anyhow::{Result, anyhow, bail};
use bayesian_ssh::models::{Snippet, SnippetRisk, TunnelKind};
use uuid::Uuid;

use crate::app_core::AppCore;
use crate::events::{CoreEvent, ToastLevel};
use crate::tunnels_live::{create_saved_tunnel, delete_saved_tunnel};

impl AppCore {
    pub fn create_snippet(
        &mut self,
        name: String,
        command: String,
        tags: Vec<String>,
        risk: SnippetRisk,
    ) -> Result<()> {
        let name = name.trim().to_string();
        let command = command.trim().to_string();
        if name.is_empty() {
            bail!("snippet name cannot be empty");
        }
        if command.is_empty() {
            bail!("snippet command cannot be empty");
        }
        let cleaned_tags = tags
            .into_iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();

        let snippet = Snippet::new(name, command, None, Vec::new(), cleaned_tags, risk);
        let db = self.open_active_db()?;
        db.add_snippet(&snippet)?;
        self.reload_from_db();
        Ok(())
    }

    pub fn delete_snippet(&mut self, id: Uuid) -> Result<()> {
        let db = self.open_active_db()?;
        let _ = db.remove_snippet(&id.to_string())?;
        self.reload_from_db();
        Ok(())
    }

    pub fn create_tunnel(
        &mut self,
        name: String,
        connection_id: Uuid,
        kind: TunnelKind,
        bind_port: u16,
        remote_host: Option<String>,
        remote_port: Option<u16>,
    ) -> Result<()> {
        let db = self.open_active_db()?;
        let _ = create_saved_tunnel(
            &db,
            name,
            kind,
            "127.0.0.1".to_string(),
            bind_port,
            remote_host,
            remote_port,
            connection_id,
        )?;
        self.reload_from_db();
        Ok(())
    }

    pub fn delete_tunnel(&mut self, id: Uuid) -> Result<()> {
        let _ = self.live_tunnels.stop_tunnel(id);
        let db = self.open_active_db()?;
        delete_saved_tunnel(&db, id)?;
        self.reload_from_db();
        Ok(())
    }

    pub fn toggle_tunnel(&mut self, id: Uuid) {
        let is_currently_active =
            self.live_tunnels.is_active(id) || self.tunnels.iter().any(|t| t.id == id && t.active);

        if is_currently_active {
            let _ = self.live_tunnels.stop_tunnel(id);
            if let Some(tunnel) = self.tunnels.iter_mut().find(|t| t.id == id) {
                tunnel.active = false;
            }
            return;
        }

        let start_res = (|| -> Result<()> {
            let db = self.open_active_db()?;
            let tunnel = db
                .tunnel(&id.to_string())?
                .ok_or_else(|| anyhow!("saved tunnel {id} not found"))?;
            let conn = db
                .connection(&tunnel.connection_id.to_string())?
                .ok_or_else(|| anyhow!("tunnel host connection not found"))?;
            self.live_tunnels.start_tunnel(tunnel, conn)
        })();

        match start_res {
            Ok(()) => {
                if let Some(tunnel) = self.tunnels.iter_mut().find(|t| t.id == id) {
                    tunnel.active = true;
                }
            }
            Err(err) => {
                self.bus.emit(CoreEvent::Toast {
                    level: ToastLevel::Error,
                    message: format!("Tunnel start failed: {err}"),
                });
            }
        }
    }
}
