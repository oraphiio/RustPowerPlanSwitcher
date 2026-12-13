fn main() {
    println!("cargo:rerun-if-changed=assets/powerplan-switch.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let target = std::env::var("TARGET").unwrap_or_default();
        let output_dir = std::env::var("OUT_DIR").expect("Cargo did not provide OUT_DIR");
        let mut resources = winres::WindowsResource::new();
        if target.ends_with("-windows-gnu") {
            resources
                .set_windres_path("x86_64-w64-mingw32-windres")
                .set_ar_path("x86_64-w64-mingw32-ar");
        }
        resources
            .set_output_directory(&output_dir)
            .set_icon("assets/powerplan-switch.ico")
            .set("FileDescription", "Power Plan Switch")
            .set("ProductName", "Power Plan Switch");
        resources
            .compile()
            .expect("failed to embed the Windows application icon");

        if target.ends_with("-windows-gnu") {
            println!(
                "cargo:rustc-link-arg={}",
                std::path::Path::new(&output_dir)
                    .join("resource.o")
                    .display()
            );
        }
    }
}
