//! Unit tests for multi-provider LLM profile persistence and legacy migration.

use bayesian_ssh::config::{AiConfig, AppConfig};
use bayesian_ssh::services::ai::synthesis::{LlmBackend, LlmProfile, make_profile_id};
use uuid::Uuid;

use crate::ai_control::AiControlPlane;

struct TempWorkspace {
    name: String,
}

impl TempWorkspace {
    fn new(prefix: &str) -> Self {
        Self {
            name: format!("{prefix}-{}", Uuid::new_v4().simple()),
        }
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        if let Some(dir) = dirs::config_dir() {
            let env_dir = dir
                .join("bayesian-ssh")
                .join("environments")
                .join(&self.name);
            let _ = std::fs::remove_dir_all(env_dir);
        }
    }
}

#[test]
fn legacy_single_backend_migrates_to_in_memory_profile() {
    let mut plane = AiControlPlane::inert();
    let legacy = LlmBackend::OpenAiCompatible {
        endpoint: "http://127.0.0.1:1234/v1".to_string(),
        model: "qwen2.5-coder-7b".to_string(),
        api_key_env: String::new(),
    };
    let ai_cfg = AiConfig {
        llm_backend: Some(legacy.clone()),
        llm_profiles: Vec::new(),
        active_llm_profile_id: None,
        ..Default::default()
    };

    plane.load_llm_profiles_from_ai_config(&ai_cfg);

    assert_eq!(plane.llm_profiles.len(), 1);
    let profile = &plane.llm_profiles[0];
    assert_eq!(
        profile.id,
        make_profile_id("LM Studio", "http://127.0.0.1:1234/v1")
    );
    assert_eq!(profile.label, "LM Studio");
    assert_eq!(profile.backend, legacy);
    assert_eq!(profile.models, vec!["qwen2.5-coder-7b".to_string()]);
    assert_eq!(
        plane.active_llm_profile_id.as_deref(),
        Some(profile.id.as_str())
    );
    assert_eq!(plane.llm_backend, Some(legacy));
    assert_eq!(plane.llm_backend_label(), "LM Studio · qwen2.5-coder-7b");
}

#[test]
fn upsert_select_delete_and_switch_active_model_persist_and_mirror_backend() {
    let ws = TempWorkspace::new("test-llm-crud");
    let mut plane = AiControlPlane::inert();

    let ollama_backend = LlmBackend::Ollama {
        endpoint: "http://127.0.0.1:11434".to_string(),
        model: "llama3.2".to_string(),
    };
    let ollama = LlmProfile {
        id: make_profile_id("Local Ollama", "http://127.0.0.1:11434"),
        label: "Local Ollama".to_string(),
        backend: ollama_backend.clone(),
        models: vec!["llama3.2".to_string()],
    };
    let openrouter_backend = LlmBackend::OpenAiCompatible {
        endpoint: "https://openrouter.ai/api/v1".to_string(),
        model: "anthropic/claude-sonnet-4".to_string(),
        api_key_env: "OPENROUTER_API_KEY".to_string(),
    };
    let openrouter = LlmProfile {
        id: make_profile_id("OpenRouter", "https://openrouter.ai/api/v1"),
        label: "OpenRouter".to_string(),
        backend: openrouter_backend.clone(),
        models: vec!["anthropic/claude-sonnet-4".to_string()],
    };

    // 1. Upsert first profile as active.
    plane
        .upsert_llm_profile(&ws.name, ollama.clone(), true)
        .expect("upsert ollama");
    assert_eq!(plane.llm_profiles().len(), 1);
    assert_eq!(
        plane.active_llm_profile_id().as_deref(),
        Some(ollama.id.as_str())
    );
    assert_eq!(plane.llm_backend, Some(ollama_backend.clone()));
    assert_eq!(plane.llm_backend_label(), "Local Ollama · llama3.2");

    // 2. Upsert second profile without making it active.
    plane
        .upsert_llm_profile(&ws.name, openrouter.clone(), false)
        .expect("upsert openrouter");
    assert_eq!(plane.llm_profiles().len(), 2);
    assert_eq!(
        plane.active_llm_profile_id().as_deref(),
        Some(ollama.id.as_str())
    );

    // 3. Save fetched models onto second profile and verify persistence.
    plane
        .set_profile_models(
            &ws.name,
            &openrouter.id,
            vec![
                "openai/gpt-4o".to_string(),
                "openai/gpt-4o".to_string(),
                " ".to_string(),
            ],
        )
        .expect("set profile models");
    let saved_or = plane
        .llm_profiles()
        .into_iter()
        .find(|p| p.id == openrouter.id)
        .unwrap();
    assert_eq!(
        saved_or.models,
        vec![
            "openai/gpt-4o".to_string(),
            "anthropic/claude-sonnet-4".to_string()
        ]
    );

    // 4. Select second profile.
    plane
        .select_llm_profile(&ws.name, &openrouter.id)
        .expect("select openrouter");
    assert_eq!(
        plane.active_llm_profile_id().as_deref(),
        Some(openrouter.id.as_str())
    );
    assert_eq!(plane.llm_backend, Some(openrouter_backend));
    assert_eq!(
        plane.llm_backend_label(),
        "OpenRouter · anthropic/claude-sonnet-4"
    );

    // 5. Switch active model on Ollama profile -> updates model, adds to models list, activates it.
    plane
        .switch_active_model(&ws.name, &ollama.id, "qwen3:8b")
        .expect("switch active model");
    assert_eq!(
        plane.active_llm_profile_id().as_deref(),
        Some(ollama.id.as_str())
    );
    assert_eq!(
        plane
            .llm_backend
            .as_ref()
            .and_then(LlmBackend::backend_model),
        Some("qwen3:8b")
    );
    assert_eq!(plane.llm_backend_label(), "Local Ollama · qwen3:8b");
    let updated_ollama = plane
        .llm_profiles()
        .into_iter()
        .find(|p| p.id == ollama.id)
        .unwrap();
    assert!(updated_ollama.models.contains(&"qwen3:8b".to_string()));
    assert!(updated_ollama.models.contains(&"llama3.2".to_string()));

    // Verify disk config mirrored llm_profiles, active_llm_profile_id, and llm_backend.
    let reloaded_cfg = AppConfig::load(Some(ws.name.clone())).expect("load config");
    assert_eq!(reloaded_cfg.ai.llm_profiles.len(), 2);
    assert_eq!(
        reloaded_cfg.ai.active_llm_profile_id.as_deref(),
        Some(ollama.id.as_str())
    );
    assert_eq!(
        reloaded_cfg
            .ai
            .llm_backend
            .as_ref()
            .and_then(LlmBackend::backend_model),
        Some("qwen3:8b")
    );

    // 6. Delete active profile -> falls back to first remaining profile (openrouter).
    plane
        .delete_llm_profile(&ws.name, &ollama.id)
        .expect("delete active ollama");
    assert_eq!(plane.llm_profiles().len(), 1);
    assert_eq!(
        plane.active_llm_profile_id().as_deref(),
        Some(openrouter.id.as_str())
    );
    assert_eq!(
        plane.llm_backend_label(),
        "OpenRouter · anthropic/claude-sonnet-4"
    );

    // 7. Delete last remaining profile -> active becomes None (offline).
    plane
        .delete_llm_profile(&ws.name, &openrouter.id)
        .expect("delete last profile");
    assert!(plane.llm_profiles().is_empty());
    assert_eq!(plane.active_llm_profile_id(), None);
    assert_eq!(plane.llm_backend, None);
    assert_eq!(plane.llm_backend_label(), "Offline Heuristics");
}
