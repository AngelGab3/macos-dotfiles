//! Shared config, theme, caching, Pomodoro, Social Lock, and macOS helpers
//! for the Sequoia Rust toolchain.

pub mod cache;
pub mod config;
pub mod features;
pub mod lock;
pub mod macos;
pub mod pomo;

pub use cache::cached_call;
pub use config::{
    cache_dir, config_file, ensure_dirs, expand_path, home_dir, load_config, load_theme,
    scripts_dir, theme_file, AppConfig, ThemeMap,
};
pub use features::{load_features, save_features, FeatureFlags};
pub use macos::{enriched_path, get_reading_mode, is_pid_alive, notify_macos, resolve_bin};
