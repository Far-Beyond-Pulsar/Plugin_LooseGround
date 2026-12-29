//! Loose ground (`pulsar.loose_ground`): the plugin's root crate, the one
//! place the plugin registers everything it contributes.
//!
//! `loose_ground_sim` is the ground itself, which knows no engine.
//! `loose_ground_component` holds the component and what runs its ground beside
//! the game. Neither registers anything; this crate does, through [`build`].

// The plugin's descriptor (`pulsar-plugin.toml`): linking this crate
// installs the plugin; a project enables it or not (`pulsar_plugins`).
pulsar_plugins::installed!("pulsar-plugin.toml", build);

/// Everything the plugin registers.
pub fn build(p: &mut pulsar_plugins::PluginBuilder) {
    runtime::build(p);
}

pub use loose_ground_component;

pub mod runtime;

// The plugin as a library of its own, loaded by the editor from `plugins/editor`
// (`cargo build -p <this package> --release --features dll`).
#[cfg(feature = "dll")]
plugin_editor_api::export_library_plugin!();
