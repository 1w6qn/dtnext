use std::{env, fs, path::Path};

fn main() {
    let root = Path::new("..");
    for input in [
        "endpoints",
        "endpoints.json",
        "response-codes.json",
        "service-codes.json",
        "type-map.json",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(input).display());
    }
    let contracts = contract_gen::Contracts::from_directory(root).expect("读取和校验协议契约");
    let out = env::var_os("OUT_DIR").expect("Cargo OUT_DIR");
    fs::write(
        Path::new(&out).join("bindings.rs"),
        contracts.bindings(true),
    )
    .expect("写入契约绑定");
}
