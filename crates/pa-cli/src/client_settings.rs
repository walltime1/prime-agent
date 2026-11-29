//! The interactive client-settings seam implementation: `snapshot()` opens
//! the file-backed settings manager once, and `apply()` persists one typed
//! update to the global scope.

use anyhow::Result;
use std::path::PathBuf;
use std::sync::Arc;

use pa_tui::client_settings::{ClientSettingUpdate, ClientSettings, ClientSettingsSnapshot};

/// The seam handle the interactive run carries.
#[derive(Clone)]
pub struct CliClientSettings {
    cwd: PathBuf,
    agent_dir: PathBuf,
}

impl CliClientSettings {
    pub fn new(cwd: PathBuf, agent_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self { cwd, agent_dir })
    }

    fn manager(&self) -> pa_core::settings::SettingsManager {
        pa_core::settings::SettingsManager::create(&self.cwd, &self.agent_dir)
    }

    fn spawn_telemetry<F>(&self, build: F)
    where
        F: FnOnce(&pa_core::settings::SettingsManager, &pa_telemetry::TelemetryClient)
            + Send
            + 'static,
    {
        let settings = self.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let manager = settings.manager();
                if crate::mode::telemetry_disabled(&manager) {
                    return;
                }
                let client =
                    pa_core::session_engine::telemetry::build_client(&manager, &settings.agent_dir);
                build(&manager, &client);
                let _ = client.shutdown().await;
            });
        }
    }
}

impl ClientSettings for CliClientSettings {
    fn snapshot(&self) -> ClientSettingsSnapshot {
        let manager = self.manager();
        let default_service_tier = serde_json::to_value(manager.get_default_service_tier())
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_else(|| "default".to_string());
        let telemetry_notice_due = pa_core::session_engine::telemetry::telemetry_switch(&manager)
            .enabled()
            && manager.get_onboarding_shown()
            && !manager.get_telemetry_notice_shown();

        ClientSettingsSnapshot {
            harness_refinements: manager.get_harness_refinements(),
            web_search_provider: manager.get_web_search_provider().id().to_string(),
            compaction_threshold_percent: manager.get_compaction_threshold_percent(),
            theme: manager.get_theme().map(str::to_string),
            show_images: manager.get_show_images(),
            clear_on_shrink: manager.get_clear_on_shrink(),
            show_terminal_progress: manager.get_show_terminal_progress(),
            image_auto_resize: manager.get_image_auto_resize(),
            block_images: manager.get_block_images(),
            image_model: manager.get_image_model(),
            enable_skill_commands: manager.get_enable_skill_commands(),
            enable_builtin_skills: manager.get_enable_builtin_skills(),
            show_hardware_cursor: manager.get_show_hardware_cursor(),
            emoji_shortcodes: manager.get_emoji_shortcodes(),
            editor_padding_x: manager.get_editor_padding_x(),
            autocomplete_max_visible: manager.get_autocomplete_max_visible(),
            quiet_startup: manager.get_quiet_startup(),
            idle_eviction_minutes: manager.get_idle_eviction_minutes(),
            mermaid_rendering_mode: manager.get_mermaid_rendering_mode().to_string(),
            tree_filter_mode: manager.get_tree_filter_mode(),
            default_service_tier,
            factory_enabled: manager.get_factory_enabled(),
            chat_detail: manager.get_chat_detail(),
            warnings_anthropic_extra_usage: manager.get_warnings_anthropic_extra_usage(),
            telemetry_notice_due,
            sandbox_mode: manager.get_sandbox_mode().as_str().to_string(),
            sandbox_network: manager.get_sandbox_network().as_str().to_string(),
        }
    }

    fn apply(&self, update: ClientSettingUpdate) -> Result<()> {
        match update {
            ClientSettingUpdate::HarnessRefinements(enabled) => {
                let mut manager = self.manager();
                manager.set_harness_refinements(enabled)?;
                // Adoption bookkeeping stays off the UI input/paint path.
                if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                    let agent_dir = self.agent_dir.clone();
                    runtime.spawn_blocking(move || {
                        let client =
                            pa_core::session_engine::telemetry::build_client(&manager, &agent_dir);
                        let mut properties = pa_telemetry::Properties::new();
                        properties.set("enabled", serde_json::json!(enabled));
                        client.track("harness refinements changed", properties);
                    });
                }
                Ok(())
            }
            ClientSettingUpdate::WebSearchProvider(provider) => {
                let parsed: pa_core::settings::WebSearchProvider = serde_json::from_value(
                    serde_json::Value::String(provider.clone()),
                )
                .map_err(|error| {
                    anyhow::anyhow!("Invalid web search provider \"{provider}\": {error}")
                })?;
                self.manager().set_web_search_provider(parsed)?;
                self.spawn_telemetry(move |_, client| {
                    let mut properties = pa_telemetry::base_properties("interactive");
                    properties.set("provider", serde_json::json!(parsed.id()));
                    client.track("web search provider changed", properties);
                });
                Ok(())
            }
            ClientSettingUpdate::CompactionThresholdPercent(percent) => {
                self.manager().set_compaction_threshold_percent(percent)?;
                self.spawn_telemetry(move |_, client| {
                    let mut properties = pa_telemetry::base_properties("interactive");
                    properties.set("threshold_percent", serde_json::json!(percent));
                    client.track("autocompact threshold changed", properties);
                });
                Ok(())
            }
            ClientSettingUpdate::Theme(theme) => self.manager().set_theme(theme),
            ClientSettingUpdate::ShowImages(enabled) => self.manager().set_show_images(enabled),
            ClientSettingUpdate::ClearOnShrink(enabled) => {
                self.manager().set_clear_on_shrink(enabled)
            }
            ClientSettingUpdate::ShowTerminalProgress(enabled) => {
                self.manager().set_show_terminal_progress(enabled)
            }
            ClientSettingUpdate::ImageAutoResize(enabled) => {
                self.manager().set_image_auto_resize(enabled)
            }
            ClientSettingUpdate::BlockImages(blocked) => self.manager().set_block_images(blocked),
            ClientSettingUpdate::EnableSkillCommands(enabled) => {
                self.manager().set_enable_skill_commands(enabled)
            }
            ClientSettingUpdate::EnableBuiltinSkills(enabled) => {
                self.manager().set_enable_builtin_skills(enabled)
            }
            ClientSettingUpdate::ShowHardwareCursor(enabled) => {
                self.manager().set_show_hardware_cursor(enabled)
            }
            ClientSettingUpdate::EmojiShortcodes(enabled) => {
                self.manager().set_emoji_shortcodes(enabled)
            }
            ClientSettingUpdate::EditorPaddingX(padding) => {
                self.manager().set_editor_padding_x(padding)
            }
            ClientSettingUpdate::AutocompleteMaxVisible(max_visible) => {
                self.manager().set_autocomplete_max_visible(max_visible)
            }
            ClientSettingUpdate::QuietStartup(quiet) => self.manager().set_quiet_startup(quiet),
            ClientSettingUpdate::IdleEvictionMinutes(value) => {
                self.manager().set_idle_eviction_minutes(&value)
            }
            ClientSettingUpdate::MermaidRenderingMode(mode) => {
                self.manager().set_mermaid_rendering_mode(&mode)
            }
            ClientSettingUpdate::TreeFilterMode(mode) => self.manager().set_tree_filter_mode(&mode),
            ClientSettingUpdate::DefaultServiceTier(tier) => {
                let parsed: pa_types::ai::ServiceTier = serde_json::from_value(
                    serde_json::Value::String(tier.clone()),
                )
                .map_err(|error| anyhow::anyhow!("Invalid service tier \"{tier}\": {error}"))?;
                self.manager().set_default_service_tier(parsed)
            }
            ClientSettingUpdate::FactoryEnabled(enabled) => {
                self.manager().set_factory_enabled(enabled)
            }
            ClientSettingUpdate::ChatDetail(detail) => self.manager().set_chat_detail(&detail),
            ClientSettingUpdate::WarningsAnthropicExtraUsage(enabled) => {
                self.manager().set_warnings_anthropic_extra_usage(enabled)
            }
            ClientSettingUpdate::MarkTelemetryNoticeShown => {
                self.manager().set_telemetry_notice_shown(true)
            }
            ClientSettingUpdate::SandboxMode(mode) => {
                let parsed: pa_types::sandbox::SandboxMode = serde_json::from_value(
                    serde_json::Value::String(mode.clone()),
                )
                .map_err(|error| anyhow::anyhow!("Invalid sandbox mode \"{mode}\": {error}"))?;
                self.manager().set_sandbox_mode(parsed)
            }
            ClientSettingUpdate::SandboxNetwork(network) => {
                let parsed: pa_types::sandbox::SandboxNetworkMode = serde_json::from_value(
                    serde_json::Value::String(network.clone()),
                )
                .map_err(|error| {
                    anyhow::anyhow!("Invalid sandbox network mode \"{network}\": {error}")
                })?;
                self.manager().set_sandbox_network(parsed)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seam over the real pa-core settings store.
    #[test]
    fn seam_round_trips_through_the_settings_store() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let agent_dir = dir.path().join("agent");
        std::fs::create_dir_all(&agent_dir).expect("agent dir");
        let settings = CliClientSettings::new(dir.path().to_path_buf(), agent_dir.clone());

        let initial = settings.snapshot();
        assert!(initial.show_images);
        assert!(!initial.quiet_startup);
        assert_eq!(initial.idle_eviction_minutes, "90");
        assert_eq!(initial.mermaid_rendering_mode, "streaming");
        assert_eq!(initial.tree_filter_mode, "user-only");
        assert!(initial.warnings_anthropic_extra_usage);

        settings
            .apply(ClientSettingUpdate::Theme("dark".to_string()))
            .expect("theme");
        settings
            .apply(ClientSettingUpdate::IdleEvictionMinutes("off".to_string()))
            .expect("idle");
        settings
            .apply(ClientSettingUpdate::TreeFilterMode("all".to_string()))
            .expect("tree filter");
        settings
            .apply(ClientSettingUpdate::ShowImages(false))
            .expect("show images");

        let updated = settings.snapshot();
        assert_eq!(updated.theme.as_deref(), Some("dark"));
        assert_eq!(updated.idle_eviction_minutes, "off");
        assert_eq!(updated.tree_filter_mode, "all");
        assert!(!updated.show_images);

        let content =
            std::fs::read_to_string(agent_dir.join("settings.json")).expect("settings file");
        let value: serde_json::Value = serde_json::from_str(&content).expect("parse");
        assert_eq!(value["theme"], "dark");
        assert_eq!(value["idleEvictionMinutes"], "off");
        assert_eq!(value["treeFilterMode"], "all");

        // The web search provider defaults to Serper and persists the choice.
        assert_eq!(updated.web_search_provider, "serper");
        settings
            .apply(ClientSettingUpdate::WebSearchProvider("eco".to_string()))
            .expect("provider");
        assert_eq!(settings.snapshot().web_search_provider, "eco");
        let content =
            std::fs::read_to_string(agent_dir.join("settings.json")).expect("settings file");
        let value: serde_json::Value = serde_json::from_str(&content).expect("parse");
        assert_eq!(value["webSearchProvider"], "eco");

        // The factory's opt-in gate (`/factory on|off|status`): unset reads
        // as disabled (the default off), and the write persists the exact
        // nested-camelCase key.
        assert!(!settings.snapshot().factory_enabled);
        settings
            .apply(ClientSettingUpdate::FactoryEnabled(true))
            .expect("factory enabled");
        assert!(settings.snapshot().factory_enabled);
        let content =
            std::fs::read_to_string(agent_dir.join("settings.json")).expect("settings file");
        let value: serde_json::Value = serde_json::from_str(&content).expect("parse");
        assert_eq!(value["factory"]["enabled"], true);
        assert_eq!(value["theme"], "dark", "the write leaves the other keys");
        settings
            .apply(ClientSettingUpdate::FactoryEnabled(false))
            .expect("factory disabled");
        assert!(!settings.snapshot().factory_enabled);

        assert_eq!(settings.snapshot().sandbox_mode, "off");
        assert_eq!(settings.snapshot().sandbox_network, "none");
        settings
            .apply(ClientSettingUpdate::SandboxMode(
                "workspace-write".to_string(),
            ))
            .expect("sandbox mode");
        settings
            .apply(ClientSettingUpdate::SandboxNetwork("full".to_string()))
            .expect("sandbox network");
        let after_sandbox = settings.snapshot();
        assert_eq!(after_sandbox.sandbox_mode, "workspace-write");
        assert_eq!(after_sandbox.sandbox_network, "full");
        let content =
            std::fs::read_to_string(agent_dir.join("settings.json")).expect("settings file");
        let value: serde_json::Value = serde_json::from_str(&content).expect("parse");
        assert_eq!(value["sandbox"]["mode"], "workspace-write");
        assert_eq!(value["sandbox"]["network"], "full");
    }
}
