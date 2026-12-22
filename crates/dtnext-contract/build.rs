use std::{env, fs, path::Path};

fn main() {
    let root = Path::new("../../contracts");
    println!("cargo:rerun-if-changed={}", root.display());
    let codes = root.join("response-codes.json");
    let contracts = contract_gen::Contracts::load(
        &root.join("endpoints.json"),
        &root.join("service-codes.json"),
        &root.join("type-map.json"),
        &codes,
        &codes,
    )
    .expect("读取和校验协议契约");
    let out = env::var_os("OUT_DIR").expect("Cargo OUT_DIR");
    fs::write(
        Path::new(&out).join("bindings.rs"),
        contracts.bindings(true),
    )
    .expect("写入契约绑定");
}
