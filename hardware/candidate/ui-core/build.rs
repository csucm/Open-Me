#[path = "../../../crates/openme-ui-core/build_icons.rs"]
mod build_icons;
fn main() {
    build_icons::generate("../../../crates/openme-ui-core/assets");
}
