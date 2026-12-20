//! Na macOS moduł rozszerzenia bez libpython potrzebuje `-undefined dynamic_lookup` także przy `cargo build`
//! (maturin dokłada to sam).

fn main() {
    pyo3_build_config::add_extension_module_link_args();
}
