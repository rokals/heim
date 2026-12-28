# Writing a Heim plugin

The guide, the Rust kit, the store and the official plugins live in their own repository:
**[rokals/heim-plugins](https://github.com/rokals/heim-plugins/blob/main/docs/PLUGINS.md)**.

On Heim's side: `src/plugin_host.rs` (the protocol), `src/plugins.rs` (running them),
`src/plugin_care.rs` (install, nightly updates, removal). `plugins/store.json` is only the copy
built into Heim, for when there is no Internet.
