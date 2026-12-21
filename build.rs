// Embeds the app icon into the .exe (shown in Explorer, Start and pinned taskbar).
fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    embed_resource::compile("assets/app.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("compile app icon resource");
}
