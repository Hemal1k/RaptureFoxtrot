//! The pages under the top bar.

mod fnhelp;
pub mod keys;
pub mod lighting;
pub mod macros;
mod menu;
mod profiles;
mod settings;

use crate::app::{App, Tab};
use crate::geom::Rect;
use crate::ui::Ui;

/// Page area below the top bar.
pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    match app.tab {
        Tab::Settings => settings::draw(app, ui, r),
        Tab::Lighting => lighting::draw(app, ui, r),
        Tab::Keys => keys::draw(app, ui, r),
        Tab::Profiles => profiles::draw(app, ui, r),
    }
}

/// A profile was opened in the editor (reset page selections).
pub fn opened(app: &mut App) {
    app.selected.clear();
    app.key_pick = None;
    app.capturing = false;
    app.macro_sel = 0;
    app.recording = false;
}

/// The page shows an animated effect.
pub fn animated(app: &App) -> bool {
    lighting::animated(app)
}

pub use menu::profile_menu;
