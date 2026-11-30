// Bakes the Supabase project URL and public key into the app at compile time.
// Real environment variables win (that is how the GitHub build gets them); otherwise .env is read.
use std::{env, fs};

fn main() {
    println!("cargo:rerun-if-changed=.env");
    let file = fs::read_to_string(".env").unwrap_or_default();
    for key in ["SUPABASE_URL", "SUPABASE_ANON_KEY"] {
        println!("cargo:rerun-if-env-changed={key}");
        let from_file = || file.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('=').map(|v| v.trim().to_string()));
        let value = env::var(key).ok().or_else(from_file).filter(|v| !v.is_empty());
        let value = value.unwrap_or_else(|| panic!("{key} is not set. Put it in .env (see README)."));
        // Everything compiled in is public. A secret key here would hand out the whole database.
        assert!(!value.starts_with("sb_secret_"), "{key} holds a SECRET key. Use the publishable (public) key.");
        println!("cargo:rustc-env={key}={value}");
    }
}
