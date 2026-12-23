fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/32x32.png");
    println!("cargo:rerun-if-changed=assets/128x128.png");
    slint_build::compile_with_config(
        "ui/main.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent".to_string()),
    )
    .unwrap();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/icon.ico");
        resource.set("ProductName", "Clash Verge Slint");
        resource.set("FileDescription", "Clash Verge Slint");
        if let Ok(ar) = std::env::var("AR_x86_64_pc_windows_gnullvm") {
            resource.set_ar_path(&ar);
        }
        resource.compile().expect("Windows icon resource");
    }
}
