//! `tracken-app` — the imgui shell: notation editor, fragment arranger, input,
//! preferences, file dialogs. (GUI scaffolding lands in the Phase 0 imgui spike.)

/// Font Awesome 5 (free) icon codepoints for UI toolbar / command icons.
#[allow(dead_code)]
mod font_awesome_5;

fn main() {
    println!("tracken {}", env!("CARGO_PKG_VERSION"));
}
