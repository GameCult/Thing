fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=../../Resources/Icons/ansuz.ico");
        #[cfg(target_os = "windows")]
        {
            let mut res = winresource::WindowsResource::new();
            res.set("FileDescription", "Ansuz")
                .set("ProductName", "Ansuz")
                .set_icon("../../Resources/Icons/ansuz.ico")
                .compile_for("ansuz")
                .expect("failed to compile Windows PE icon resource");
        }
    }
}
