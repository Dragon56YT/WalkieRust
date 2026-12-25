fn main() {
    slint_build::compile("ui/app.slint").unwrap();

    // Icono definitivo incrustado en el .exe (taskbar, bandeja, explorador).
    // Solo cuando el objetivo es Windows; en otros casos es un no-op (0 dependencias de ejecución).
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" {
        let mut res = winresource::WindowsResource::new();
        // ID 1 (por defecto): winit lo usa para la ventana y la bandeja lo carga en tray.rs.
        res.set_icon("assets/icon.ico");
        res.compile().expect("icono en recursos del exe");
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
}
