fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=resources/windows/app.rc");
        println!("cargo:rerun-if-changed=resources/windows/app.ico");
        embed_resource::compile_for(
            "resources/windows/app.rc",
            ["dtnext-gpui"],
            embed_resource::NONE,
        )
        .manifest_required()
        .expect("failed to embed the DoctorateNext application icon");
    }
}
