//! The client-settings seam: pa-tui depends on pa-types only, so
//! interactive commands that read or persist user settings call this
//! trait; the composition root (pa-cli) implements it over the real
//! settings manager. Updates persist to the global scope.

use anyhow::Result;

/// A consistent point-in-time view of all client-readable settings.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // Mirrors the interactive settings snapshot.
pub struct ClientSettingsSnapshot {
    pub harness_refinements: bool,
    pub web_search_provider: String,
    pub compaction_threshold_percent: f64,
    pub theme: Option<String>,
    pub show_images: bool,
    pub clear_on_shrink: bool,
    pub show_terminal_progress: bool,
    pub image_auto_resize: bool,
    pub block_images: bool,
    pub image_model: Option<String>,
    pub enable_skill_commands: bool,
    pub enable_builtin_skills: bool,
    pub show_hardware_cursor: bool,
    pub emoji_shortcodes: bool,
    pub editor_padding_x: u64,
    pub autocomplete_max_visible: u64,
    pub quiet_startup: bool,
    pub idle_eviction_minutes: String,
    pub mermaid_rendering_mode: String,
    pub tree_filter_mode: String,
    pub default_service_tier: String,
    pub factory_enabled: bool,
    pub chat_detail: String,
    pub warnings_anthropic_extra_usage: bool,
    pub telemetry_notice_due: bool,
    pub sandbox_mode: String,
    pub sandbox_network: String,
}

impl Default for ClientSettingsSnapshot {
    fn default() -> Self {
        Self {
            harness_refinements: true,
            web_search_provider: "serper".to_string(),
            compaction_threshold_percent: 95.0,
            theme: None,
            show_images: true,
            clear_on_shrink: false,
            show_terminal_progress: false,
            image_auto_resize: true,
            block_images: false,
            image_model: None,
            enable_skill_commands: true,
            enable_builtin_skills: true,
            show_hardware_cursor: false,
            emoji_shortcodes: true,
            editor_padding_x: 0,
            autocomplete_max_visible: 5,
            quiet_startup: false,
            idle_eviction_minutes: "90".to_string(),
            mermaid_rendering_mode: "streaming".to_string(),
            tree_filter_mode: "user-only".to_string(),
            default_service_tier: "default".to_string(),
            factory_enabled: false,
            chat_detail: "overview".to_string(),
            warnings_anthropic_extra_usage: true,
            telemetry_notice_due: false,
            sandbox_mode: "workspace-write".to_string(),
            sandbox_network: "none".to_string(),
        }
    }
}

/// One typed setting mutation persisted to the global scope.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientSettingUpdate {
    HarnessRefinements(bool),
    WebSearchProvider(String),
    CompactionThresholdPercent(f64),
    Theme(String),
    ShowImages(bool),
    ClearOnShrink(bool),
    ShowTerminalProgress(bool),
    ImageAutoResize(bool),
    BlockImages(bool),
    EnableSkillCommands(bool),
    EnableBuiltinSkills(bool),
    ShowHardwareCursor(bool),
    EmojiShortcodes(bool),
    EditorPaddingX(u64),
    AutocompleteMaxVisible(u64),
    QuietStartup(bool),
    IdleEvictionMinutes(String),
    MermaidRenderingMode(String),
    TreeFilterMode(String),
    DefaultServiceTier(String),
    FactoryEnabled(bool),
    ChatDetail(String),
    WarningsAnthropicExtraUsage(bool),
    MarkTelemetryNoticeShown,
    SandboxMode(String),
    SandboxNetwork(String),
}

/// The client-settings seam: `pa-tui` reads a single snapshot and applies typed
/// updates; `pa-cli` implements this over `SettingsManager`.
pub trait ClientSettings: Send + Sync {
    /// Load a consistent snapshot of all client-readable settings.
    fn snapshot(&self) -> ClientSettingsSnapshot;

    /// Persist a single setting update to the global scope.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the value is invalid or the settings store fails.
    fn apply(&self, update: ClientSettingUpdate) -> Result<()>;
}
