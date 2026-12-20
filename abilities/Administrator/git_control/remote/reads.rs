//! Source Control's read-only tools. Compiled by this pack and by the native catalog crate
//! (`crates/modules/abilities/catalog`), so both agree on which calls only read.
pub fn is_read(name: &str) -> bool {
    matches!(name, "source_remote_read" | "source_site_status")
}
