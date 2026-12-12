//! rust-server with the example plugin: `eq-plugin-example [server folder]`.

use std::path::PathBuf;

fn main() {
    let dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let plugins = eq_plugin::PluginSet::new().add(eq_plugin_example::Hello);
    std::process::exit(plugins.run_server(&dir));
}
