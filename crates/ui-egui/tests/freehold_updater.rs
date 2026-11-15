//! FH-21, the updater's identity. craft-update's suite entry knows the program as `filmcraft` /
//! "FilmCraft"; Freehold Film overrides id, name and developer, so the update prompt names Freehold
//! Film and an approved-release file (`FREEHOLD_APPROVED_RELEASE`, `app: "freehold-film"`) is taken
//! as this program's, not refused as another tool's (the gap EffectCraft's first Freehold build had).
//! Written by brandkit.
#![cfg(not(target_arch = "wasm32"))]

#[test]
fn the_updater_knows_freehold_film_by_its_own_id() {
    let app = &filmcraft_ui_egui::UPDATE_APP;
    assert_eq!(app.id, "freehold-film");
    assert_eq!(app.name, "Freehold Film");
    assert_eq!(app.developer, "Freehold");
    assert_ne!(app.id, craft_update::suite::FILMCRAFT.id, "the suite entry's own id would name upstream's program");
}
