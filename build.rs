//! Windows : intègre l'icône à l'exécutable (explorateur, barre des tâches).
//! Le dessin vient de `src/icon_render.rs`, aussi utilisé pour la fenêtre.

#[path = "src/icon_render.rs"]
mod icon_render;

fn main() {
    println!("cargo:rerun-if-changed=src/icon_render.rs");
    println!("cargo:rerun-if-changed=build.rs");
    // La cible compte, pas l'hôte : on cross-compile depuis Linux.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"))
        .join("zabbix-widget.ico");
    std::fs::write(&out, icon_render::ico(&[16, 24, 32, 48, 64, 128, 256])).expect("écriture .ico");
    winresource::WindowsResource::new()
        .set_icon(out.to_str().expect("chemin .ico"))
        .compile()
        .expect("compilation des ressources Windows");
}
