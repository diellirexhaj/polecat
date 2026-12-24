//! The link to the board. A [`Session`] speaks the protocol of `firmware/PROTOCOL.md` over any
//! [`Port`]: a serial port with a real board, or a [`VirtualBoard`] with a simulated machine behind it.
//!
//! Nothing here waits or starts a clock. The app calls [`Session::poll`] in every frame, which also works
//! in a browser.

// `!(a < b)` is also true when one of them is not a number, and that is what the checks here are for.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

mod protocol;
#[cfg(not(target_arch = "wasm32"))]
mod serial;
mod session;
mod virtual_board;

pub use session::{BoardInfo, Experiment, Phase, Session};
pub use virtual_board::VirtualBoard;

/// A stream of bytes to a board and back.
pub trait Port {
    /// Adds what has arrived to `into`. Never waits.
    fn read(&mut self, into: &mut Vec<u8>) -> Result<(), String>;
    fn write(&mut self, bytes: &[u8]) -> Result<(), String>;
    /// Starts the board again, if the port can do that. Many boards do when a signal line of the port moves.
    fn restart(&mut self) {}
    /// Time has passed. A real board notices by itself, the virtual one moves its machine here.
    fn elapse(&mut self, _seconds: f64) {}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortInfo {
    /// What [`open`] wants, for example `COM5` or `/dev/ttyACM0`.
    pub name: String,
    /// For people, for example `COM5, Arduino Uno`.
    pub label: String,
}

/// Serial ports of this computer, those with a known board first. Empty in the browser.
pub fn ports() -> Vec<PortInfo> {
    #[cfg(not(target_arch = "wasm32"))]
    return serial::ports();
    #[cfg(target_arch = "wasm32")]
    vec![]
}

/// Opens a serial port. Many boards start again when this happens, which takes up to two seconds.
pub fn open(name: &str, baud: u32) -> Result<Box<dyn Port>, String> {
    #[cfg(not(target_arch = "wasm32"))]
    return serial::open(name, baud);
    #[cfg(target_arch = "wasm32")]
    Err(format!("A browser cannot open {name} at {baud} baud. Use the desktop app for a real board, or try the virtual board here."))
}
