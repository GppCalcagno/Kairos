// Google OAuth client for Drive sync: compiled in from environment variables
// KAIROS_GOOGLE_CLIENT_ID / KAIROS_GOOGLE_CLIENT_SECRET, or from the git-ignored
// file `.env.google` at the repo root (KEY=value lines). Without them the app
// still builds; sync just shows as "not set up".
fn main() {
    println!("cargo:rerun-if-changed=../.env.google");
    println!("cargo:rerun-if-env-changed=KAIROS_GOOGLE_CLIENT_ID");
    println!("cargo:rerun-if-env-changed=KAIROS_GOOGLE_CLIENT_SECRET");
    if let Ok(text) = std::fs::read_to_string("../.env.google") {
        for line in text.lines() {
            if let Some((key, value)) = line.split_once('=') {
                let (key, value) = (key.trim(), value.trim().trim_matches('"'));
                if key.starts_with("KAIROS_GOOGLE_") && std::env::var(key).is_err() {
                    println!("cargo:rustc-env={key}={value}");
                }
            }
        }
    }
    tauri_build::build()
}
