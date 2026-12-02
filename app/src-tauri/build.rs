fn main() {
    // `tauri::generate_context!` embeds `frontendDist` and fails to compile when the
    // directory is missing. It is git-ignored build output, so a fresh checkout running
    // `cargo build/clippy/test --workspace` (CI, no `npm run build`) needs a placeholder.
    let dist = std::path::Path::new("../dist");
    if !dist.exists() {
        let _ = std::fs::create_dir_all(dist);
    }
    tauri_build::build()
}
