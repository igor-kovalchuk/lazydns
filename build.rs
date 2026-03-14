use std::path::Path;

fn main() {
    // Tell rustc's cfg checker about the custom cfg so `#[cfg(webui_dist)]` doesn't warn
    println!("cargo:rustc-check-cfg=cfg(webui_dist)");

    // If webui/dist exists at build time, set a cfg flag for conditional compilation
    if Path::new("webui/dist").exists() {
        println!("cargo:rustc-cfg=webui_dist");
    } else if std::env::var("CARGO_FEATURE_WEB_EMBED").is_ok() {
        // Only warn when web-embed feature is enabled but dist is missing
        println!("cargo:warning=webui/dist not found; building without embedded webui assets");
    }
}
