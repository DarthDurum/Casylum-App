fn main() {
    // Baked in with option_env! (see src/mcp/google.rs).
    println!("cargo:rerun-if-env-changed=CASYLUM_GOOGLE_CLIENT_ID");
    println!("cargo:rerun-if-env-changed=CASYLUM_GOOGLE_CLIENT_SECRET");
    tauri_build::build()
}
