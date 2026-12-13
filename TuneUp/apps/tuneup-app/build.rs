fn main() {
    #[cfg(target_os = "windows")]
    {
        // Embed the application icon into tuneup.exe (Explorer/taskbar).
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../ui/icons/app-icon.ico");
        res.compile().expect("failed to embed the application icon");
    }
    println!("cargo:rerun-if-changed=../../ui/icons/app-icon.ico");
}
