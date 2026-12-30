use crate::cli::utils::resolve_connection;
use crate::config::AppConfig;
use crate::models::Connection;
use crate::services::SshService;
use crate::ui::{Glyph, Style};
use anyhow::Result;
use tracing::info;

/// Which connection `bssh edit` targets and what to change on it.
pub struct EditArgs {
    pub target: String,
    pub changes: ConnectionEdit,
}

/// Field changes for one connection; `None`/`false`/empty means "leave as is".
pub struct ConnectionEdit {
    pub name: Option<String>,
    pub host: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub kerberos: Option<bool>,
    pub bastion: Option<String>,
    /// Drop the bastion and its user (applied after `bastion`).
    pub no_bastion: bool,
    pub bastion_user: Option<String>,
    pub key: Option<String>,
    /// `Some(true)` turns agent forwarding on, `Some(false)` turns it off.
    pub forward_agent: Option<bool>,
    pub add_tags: Vec<String>,
    pub remove_tags: Vec<String>,
    /// `Some(true|false)` updates `provider_meta.jump_via_hypervisor` and records an override.
    pub jump_via_hypervisor: Option<bool>,
    /// Clear all local override flags so future inventory syncs can update fields again.
    pub reset_overrides: bool,
}

impl ConnectionEdit {
    fn apply(self, connection: &mut Connection) {
        if self.reset_overrides {
            connection.clear_all_overrides();
        }
        if let Some(name) = self.name {
            connection.name = name;
        }
        if let Some(host) = self.host {
            connection.host = host;
            connection.mark_override("host");
        }
        if let Some(user) = self.user {
            connection.user = user;
            connection.mark_override("user");
        }
        if let Some(port) = self.port {
            connection.port = port;
            connection.mark_override("port");
        }
        if let Some(kerberos) = self.kerberos {
            connection.use_kerberos = kerberos;
            connection.mark_override("use_kerberos");
        }
        if let Some(bastion) = self.bastion {
            connection.bastion = Some(bastion);
            connection.mark_override("bastion");
        }
        if self.no_bastion {
            connection.bastion = None;
            connection.bastion_user = None;
            connection.mark_override("bastion");
            connection.mark_override("bastion_user");
        }
        if let Some(bastion_user) = self.bastion_user {
            connection.bastion_user = Some(bastion_user);
            connection.mark_override("bastion_user");
        }
        if let Some(key) = self.key {
            connection.key_path = Some(key);
            connection.mark_override("key_path");
        }
        if let Some(forward_agent) = self.forward_agent {
            connection.forward_agent = forward_agent;
            connection.mark_override("forward_agent");
        }
        if let Some(jump) = self.jump_via_hypervisor {
            connection
                .provider_meta
                .get_or_insert_with(Default::default)
                .jump_via_hypervisor = jump;
            connection.mark_override("jump_via_hypervisor");
        }

        for tag in self.add_tags {
            connection.add_tag(tag);
        }
        for tag in self.remove_tags {
            connection.remove_tag(&tag);
        }
    }
}

pub async fn execute(args: EditArgs, config: AppConfig) -> Result<()> {
    let EditArgs { target, changes } = args;
    info!("Editing connection: {}", target);

    let ssh_service = SshService::new(config.clone())?;
    let connection = resolve_connection(&ssh_service, &target, "edit", false, &config).await?;
    update_connection(ssh_service, connection, changes).await
}

async fn update_connection(
    ssh_service: SshService,
    mut connection: Connection,
    changes: ConnectionEdit,
) -> Result<()> {
    let reset_overrides = changes.reset_overrides;
    changes.apply(&mut connection);

    // Update in database
    ssh_service.update_connection(connection.clone()).await?;

    let style = Style::terminal();
    println!(
        "{} Connection '{}' updated successfully!",
        style.mark(Glyph::Ok),
        connection.name
    );
    if reset_overrides {
        println!(
            "{} Cleared previous local override markers for '{}'.",
            style.mark(Glyph::Undo),
            connection.name
        );
    }
    println!("\nUpdated connection details:");
    println!("  Name: {}", connection.name);
    println!("  Host: {}:{}", connection.host, connection.port);
    println!("  User: {}", connection.user);
    if let Some(bastion) = &connection.bastion {
        println!(
            "  Bastion: {}@{}",
            connection
                .bastion_user
                .as_deref()
                .unwrap_or(&connection.user),
            bastion
        );
    }
    println!(
        "  Kerberos: {}",
        if connection.use_kerberos {
            "Enabled"
        } else {
            "Disabled"
        }
    );
    println!(
        "  Agent forwarding: {}",
        if connection.forward_agent {
            "Enabled"
        } else {
            "Disabled"
        }
    );
    if let Some(meta) = &connection.provider_meta {
        println!(
            "  Jump via hypervisor: {}",
            if meta.jump_via_hypervisor {
                "Enabled"
            } else {
                "Disabled"
            }
        );
    }
    if !connection.local_overrides.is_empty() {
        println!(
            "  Local overrides: {}",
            connection.local_overrides.join(", ")
        );
    }
    if !connection.tags.is_empty() {
        println!("  Tags: {}", connection.tags.join(", "));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection() -> Connection {
        let mut c = Connection {
            bastion: Some("jump".to_string()),
            bastion_user: Some("ops".to_string()),
            ..Connection::new(
                "web".to_string(),
                "web.example.com".to_string(),
                "deploy".to_string(),
                22,
            )
        };
        c.add_tag("prod".to_string());
        c
    }

    fn no_changes() -> ConnectionEdit {
        ConnectionEdit {
            name: None,
            host: None,
            user: None,
            port: None,
            kerberos: None,
            bastion: None,
            no_bastion: false,
            bastion_user: None,
            key: None,
            forward_agent: None,
            add_tags: Vec::new(),
            remove_tags: Vec::new(),
            jump_via_hypervisor: None,
            reset_overrides: false,
        }
    }

    #[test]
    fn empty_edit_leaves_connection_untouched() {
        let mut c = connection();
        no_changes().apply(&mut c);
        assert_eq!(c.host, "web.example.com");
        assert_eq!(c.bastion.as_deref(), Some("jump"));
        assert_eq!(c.tags, vec!["prod"]);
        assert!(c.local_overrides.is_empty());
    }

    #[test]
    fn no_bastion_clears_bastion_then_bastion_user_applies() {
        let mut c = connection();
        ConnectionEdit {
            no_bastion: true,
            ..no_changes()
        }
        .apply(&mut c);
        assert_eq!(c.bastion, None);
        assert_eq!(c.bastion_user, None);
        assert!(c.is_overridden("bastion"));
        assert!(c.is_overridden("bastion_user"));

        ConnectionEdit {
            no_bastion: true,
            bastion_user: Some("late".to_string()),
            ..no_changes()
        }
        .apply(&mut c);
        assert_eq!(c.bastion_user.as_deref(), Some("late"));
    }

    #[test]
    fn forward_agent_and_tags_apply() {
        let mut c = connection();
        ConnectionEdit {
            forward_agent: Some(true),
            add_tags: vec!["db".to_string(), "prod".to_string()],
            remove_tags: vec![" prod ".to_string()],
            ..no_changes()
        }
        .apply(&mut c);
        assert!(c.forward_agent);
        assert!(c.is_overridden("forward_agent"));
        assert_eq!(c.tags, vec!["db"]);

        ConnectionEdit {
            forward_agent: Some(false),
            ..no_changes()
        }
        .apply(&mut c);
        assert!(!c.forward_agent);
    }

    #[test]
    fn explicit_field_edits_mark_overrides_and_jump_via_hypervisor() {
        let mut c = connection();
        ConnectionEdit {
            host: Some("10.0.0.2".into()),
            port: Some(2222),
            user: Some("admin".into()),
            bastion: Some("b.example.com".into()),
            bastion_user: Some("jumpuser".into()),
            key: Some("~/.ssh/id_ed25519".into()),
            forward_agent: Some(true),
            kerberos: Some(true),
            jump_via_hypervisor: Some(true),
            ..no_changes()
        }
        .apply(&mut c);

        for field in [
            "bastion",
            "bastion_user",
            "forward_agent",
            "host",
            "jump_via_hypervisor",
            "key_path",
            "port",
            "use_kerberos",
            "user",
        ] {
            assert!(c.is_overridden(field), "expected override for {field}");
        }
        assert!(c.provider_meta.as_ref().unwrap().jump_via_hypervisor);

        ConnectionEdit {
            reset_overrides: true,
            ..no_changes()
        }
        .apply(&mut c);
        assert!(c.local_overrides.is_empty());
    }

    #[test]
    fn reset_overrides_clears_old_markers_before_new_edits() {
        let mut c = connection();
        c.mark_override("host");
        c.mark_override("port");
        ConnectionEdit {
            reset_overrides: true,
            user: Some("newuser".into()),
            ..no_changes()
        }
        .apply(&mut c);
        assert_eq!(c.local_overrides, vec!["user"]);
    }

    #[test]
    fn edit_jump_and_reset_flags_parse() {
        use crate::cli::parser::{Cli, Commands};
        use clap::Parser;

        let cli = Cli::try_parse_from([
            "bssh",
            "edit",
            "vm1",
            "--jump-via-hypervisor",
            "true",
            "--reset-overrides",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Edit(ref args))
                if args.target == "vm1"
                    && args.jump_via_hypervisor == Some(true)
                    && args.reset_overrides
        ));
    }
}
