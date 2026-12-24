//! Pictures of the window can only be made on the desktop.

use crate::app::App;

pub struct Shot;

impl Shot {
    pub fn step(&mut self, _ctx: &egui::Context, _app: &mut App) -> bool {
        false
    }
}
