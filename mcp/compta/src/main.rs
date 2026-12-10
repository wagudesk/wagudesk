//! The binary: its code is the library (src/lib.rs), so that one binary can
//! also hold several services (stack/shards.toml `mode`, cp/src/shards.rs).
fn main() -> impl std::process::Termination {
    mcp_compta::main()
}
