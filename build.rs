fn main() {
    println!("cargo:rerun-if-changed=assets/lemon.rc");
    println!("cargo:rerun-if-changed=assets/lemon.ico");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_resource::compile(
            "assets/lemon.rc",
            embed_resource::ParamsIncludeDirs(["assets"]),
        )
        .manifest_optional()
        .expect("Could not compile the Lemon app icon");
    }
}
