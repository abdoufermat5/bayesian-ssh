use super::{
    AiConfig, AppConfig, AppConfigUpdates, AuthConfig, DisplayTimezone, PredictionConfig,
    RecordingConfig, TransportConfig, UpdateConfig, atomic_write, enforce_secure_dir,
    enforce_secure_file, ensure_secure_dir,
};
use anyhow::{Context, Result};
use std::path::{Component, PathBuf};

impl AppConfig {
    pub fn active_env() -> String {
        let config_dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("~/.config"))
            .join("bayesian-ssh");
        let env_file = config_dir.join("active_env");
        let env = std::fs::read_to_string(&env_file)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if env.is_empty() {
            return "default".to_string();
        }
        if let Err(e) = Self::validate_env_name(&env) {
            eprintln!("[warn] ignoring '{}': {e}", env_file.display());
            return "default".to_string();
        }
        env
    }

    pub fn set_active_env(env: &str) -> Result<()> {
        Self::validate_env_name(env)?;
        let config_dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("~/.config"))
            .join("bayesian-ssh");
        ensure_secure_dir(&config_dir)?;
        let env_file = config_dir.join("active_env");
        atomic_write(&env_file, env)?;
        enforce_secure_file(&env_file);
        Ok(())
    }

    fn migrate_legacy_config(config_dir: &std::path::Path) -> Result<()> {
        let default_env_dir = config_dir.join("environments").join("default");
        if !default_env_dir.exists() {
            ensure_secure_dir(&default_env_dir)?;

            let legacy_config = config_dir.join("config.json");
            if legacy_config.exists() {
                std::fs::rename(&legacy_config, default_env_dir.join("config.json"))?;
            }

            let legacy_db = config_dir.join("history.db");
            if legacy_db.exists() {
                std::fs::rename(&legacy_db, default_env_dir.join("history.db"))?;
            }
        }
        Ok(())
    }

    pub fn load(env_override: Option<String>) -> Result<Self> {
        let config_dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("~/.config"))
            .join("bayesian-ssh");

        ensure_secure_dir(&config_dir)?;
        Self::migrate_legacy_config(&config_dir)?;

        let environment = env_override.unwrap_or_else(Self::active_env);
        Self::validate_env_name(&environment)?;
        let env_dir = config_dir.join("environments").join(&environment);
        ensure_secure_dir(&env_dir)?;

        let config_file = env_dir.join("config.json");

        let mut config = if config_file.exists() {
            let content = std::fs::read_to_string(&config_file)?;
            let mut cfg: AppConfig = serde_json::from_str(&content)
                .with_context(|| format!("parse config file '{}'", config_file.display()))?;
            cfg.environment = environment.clone();
            // `info` used to be the default, so a stored `info` is almost
            // always that default and not a choice. Quiet it once; later
            // `config --log-level info` sticks because the flag is set.
            if !cfg.log_level_migrated {
                if cfg.log_level.eq_ignore_ascii_case("info") {
                    cfg.log_level = "warn".to_string();
                }
                cfg.log_level_migrated = true;
                // Best effort: a config dir that can't be written must not break
                // every command; the migration simply runs again next time.
                let _ = cfg.save();
            }
            cfg
        } else {
            let cfg = Self::default_for_env(&environment);
            cfg.save()?;
            cfg
        };

        // A hand-edited policy the parser does not recognise must not weaken
        // verification: fall back to `strict` (not `accept-new`) and say so.
        // Best effort write, like the log-level migration: an unwritable
        // config dir must not break every command.
        if let Some(bad) = config.transport.sanitise_host_key_policy() {
            eprintln!(
                "[warn] unknown transport.strict_host_key_checking '{}'; \
                 using 'strict' (valid: strict, accept-new, off)",
                bad.escape_debug()
            );
            let _ = config.save();
        }

        // Ensure database path is absolute and uses the environment dir.
        // `starts_with` is purely lexical, so also reject `..` components
        // (`<env_dir>/../../elsewhere.db` would otherwise pass).
        if config.database_path.is_relative()
            || !config.database_path.starts_with(&env_dir)
            || config
                .database_path
                .components()
                .any(|c| c == Component::ParentDir)
        {
            config.database_path = env_dir.join("history.db");
            config.save()?;
        }

        Ok(config)
    }

    pub fn default_for_env(env: &str) -> Self {
        let config_dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("~/.config"))
            .join("bayesian-ssh");
        let env_dir = config_dir.join("environments").join(env);

        Self {
            environment: env.to_string(),
            database_path: env_dir.join("history.db"),
            default_user: whoami::username(),
            default_bastion: None,
            default_bastion_user: None,
            default_port: 22,
            use_kerberos_by_default: false,
            ssh_config_path: dirs::home_dir().map(|h| h.join(".ssh/config")),
            log_level: "warn".to_string(),
            log_level_migrated: true,
            auto_save_history: true,
            max_history_size: 1000,
            search_mode: "bayesian".to_string(),
            transport: TransportConfig::default(),
            auth: AuthConfig::default(),
            recording: RecordingConfig::default(),
            prediction: PredictionConfig::default(),
            ai: AiConfig::default(),
            updates: UpdateConfig::default(),
            timezone: DisplayTimezone::default(),
        }
    }

    /// The `config.json` this environment loads and saves.
    pub fn config_file(&self) -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("~/.config"))
            .join("bayesian-ssh")
            .join("environments")
            .join(&self.environment)
            .join("config.json")
    }

    pub fn save(&self) -> Result<()> {
        Self::validate_env_name(&self.environment)?;
        let config_dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("~/.config"))
            .join("bayesian-ssh");

        let env_dir = config_dir.join("environments").join(&self.environment);
        ensure_secure_dir(&env_dir)?;
        enforce_secure_dir(&config_dir);

        let config_file = env_dir.join("config.json");
        let content = serde_json::to_string_pretty(self)?;

        // Atomic write: write to a temp file in the same directory, then
        // rename into place. A crash mid-write can no longer corrupt the
        // config (previously `fs::write` truncated in place).
        atomic_write(&config_file, &content)?;
        enforce_secure_file(&config_file);

        Ok(())
    }

    pub fn update(&mut self, updates: AppConfigUpdates) -> Result<()> {
        if let Some(user) = updates.default_user {
            self.default_user = user;
        }
        if let Some(bastion) = updates.default_bastion {
            self.default_bastion = bastion;
        }
        if let Some(bastion_user) = updates.default_bastion_user {
            self.default_bastion_user = bastion_user;
        }
        if let Some(port) = updates.default_port {
            self.default_port = port;
        }
        if let Some(use_kerberos) = updates.use_kerberos_by_default {
            self.use_kerberos_by_default = use_kerberos;
        }
        if let Some(log_level) = updates.log_level {
            self.log_level = log_level;
        }
        if let Some(auto_save) = updates.auto_save_history {
            self.auto_save_history = auto_save;
        }
        if let Some(max_size) = updates.max_history_size {
            self.max_history_size = max_size;
        }
        if let Some(search_mode) = updates.search_mode
            && (search_mode == "bayesian" || search_mode == "fuzzy")
        {
            self.search_mode = search_mode;
        }
        if let Some(enabled) = updates.recording_enabled {
            self.recording.enabled = enabled;
        }
        if let Some(tags) = updates.recording_tags {
            self.recording.tags = tags;
        }
        if let Some(prediction_enabled) = updates.prediction_enabled {
            self.prediction.enabled = prediction_enabled;
        }
        if let Some(capture_cwd) = updates.capture_cwd {
            self.prediction.capture_cwd = capture_cwd;
        }

        if let Some(policy) = updates.strict_host_key_checking {
            self.transport.strict_host_key_checking = policy.as_str().to_string();
        }
        if let Some(timezone) = updates.timezone {
            self.timezone = timezone;
        }

        self.save()
    }
}
