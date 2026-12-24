fn main() {
    nuk_build::compile("ui/main.slint");

    println!("cargo::rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico") // Resource 1, which the tray uses too.
            .set("FileDescription", "Blender Bench")
            .set("ProductName", "Blender Bench")
            .compile()
            .expect("the icon did not get into the exe");
    }
}
