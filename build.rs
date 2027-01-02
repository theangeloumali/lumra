//! Gives `lumra.exe` its version and icon.
#[path = "tools/shader.rs"]
mod shader;
#[path = "tools/version.rs"]
mod version;

fn main() {
    println!("cargo:rerun-if-changed=tools/version.rs");
    // Only the small program that looks for updates needs these two, so the desktop does not load them.
    for dll in ["winhttp.dll", "bcrypt.dll"] {
        println!("cargo:rustc-link-arg=/DELAYLOAD:{dll}");
    }
    println!("cargo:rustc-link-arg=delayimp.lib");
    shader::put("src/lens.hlsl", c"vs", c"vs_5_0");
    shader::put("src/lens.hlsl", c"ps", c"ps_5_0");
    version::put("bins", "lumra.exe", "Lumra", Some("assets/lumra.ico"));
}
