//! A device's mini view (`mini-view/1`): the picture a mixer insert slot shows, as pixels the host
//! owns, and the handles a person drags in it. At the level of pixels, like the editor: this module
//! knows nothing of how a device draws (the Zonus devices draw with `zonus-ui` and its CPU
//! renderer, `zonus-ui-raster`).
//!
//! Everything here runs on the host's main thread. A device never writes its own parameters from
//! here: a drag returns what it would set, and the host applies it live and commits one undoable
//! edit on release.

use crate::editor::EditorContext;

/// One instance's mini view; `DeviceDef::mini_view` makes one per plugin instance, so it may keep
/// what it draws with (a renderer, its caches) between renders.
pub trait MiniView: Send {
    /// Whether the picture moves with the audio (the host redraws it on its meter tick), rather
    /// than only when the parameters move.
    fn is_live(&self) -> bool {
        false
    }

    /// Draws the picture into `pixels`: `height` rows of `stride` bytes, 4 bytes a pixel in the
    /// order B, G, R, A with straight alpha, over `background_argb` (0xAARRGGBB). `context` reads
    /// the values, the gain reduction and the metering slots. False when nothing was drawn.
    fn render(
        &mut self,
        context: &EditorContext,
        pixels: &mut [u8],
        width: u32,
        height: u32,
        stride: usize,
        background_argb: u32,
    ) -> bool;

    /// The draggable handle at (x, y) of a picture `width` x `height`, if any. Its number means
    /// nothing to the host; it hands it back to `drag_to`.
    fn handle_at(
        &mut self,
        _context: &EditorContext,
        _width: u32,
        _height: u32,
        _x: i32,
        _y: i32,
    ) -> Option<i32> {
        None
    }

    /// What dragging `handle` to (x, y) sets: (parameter key, plain value) pairs. Stateless: the
    /// host keeps the handle, and the pairs are answered from the place alone.
    fn drag_to(
        &mut self,
        _context: &EditorContext,
        _handle: i32,
        _width: u32,
        _height: u32,
        _x: i32,
        _y: i32,
    ) -> Vec<(&'static str, f64)> {
        Vec::new()
    }
}
