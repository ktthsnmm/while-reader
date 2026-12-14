fn main() {
    // 页面能调用的命令：自己的页面（tauri://）走 ipc / read_xlsx / pdf_asset，
    // 查词小窗里的页面（自带的、或者课堂播放器的）只许调 lookup_msg（见 capabilities/）
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(&["ipc", "read_xlsx", "pdf_asset", "import_book", "lookup_msg", "dev_log", "dev_result"])),
    )
    .expect("tauri build");
}
