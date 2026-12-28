//! Workspace & Deck settings: presets, floating dock builder, and component toggles.

mod dock_builder;
mod modules;
mod presets;

pub(super) use self::dock_builder::render_dock_builder_card;
pub(super) use self::modules::render_components_card;
pub(super) use self::presets::render_presets_card;
