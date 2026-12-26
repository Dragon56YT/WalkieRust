fn main() {
    slint_build::compile("ui/app.slint").unwrap();

    // Iconos incrustados en el .exe (taskbar, bandeja, explorador).
    // ID 1: normal (ventana) · ID 2: en llamada · ID 3: silenciado (bandeja dinámica).
    // Solo cuando el objetivo es Windows; en otros casos es un no-op.
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" {
        let mut res = winresource::WindowsResource::new();
        res.set_icon_with_id("assets/icon.ico", "1");
        res.set_icon_with_id("assets/icon_llamada.ico", "2");
        res.set_icon_with_id("assets/icon_mute.ico", "3");
        res.compile().expect("iconos en recursos del exe");
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon_llamada.ico");
    println!("cargo:rerun-if-changed=assets/icon_mute.ico");
}
