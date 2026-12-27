//! What a host asks a device besides its audio: ports, latency, tail, gain reduction, sidechains.

use std::ffi::CStr;

use zonus_clap_sys::*;

use crate::Instance;

/// An audio port, as the device lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortInfo {
    pub id: u32,
    pub name: String,
    pub channels: u32,
    pub flags: u32,
    /// `"mono"`, `"stereo"`, or empty for a wider port that names no speakers.
    pub port_type: String,
    pub in_place_pair: u32,
}

impl Instance {
    /// The audio ports on one side, in order (input 0 the main bus, then the sidechains).
    pub fn audio_ports(&self, is_input: bool) -> Vec<PortInfo> {
        let Some(p): Option<&clap_plugin_audio_ports_t> = self.ext(CLAP_EXT_AUDIO_PORTS) else {
            return Vec::new();
        };
        // SAFETY: a live plugin; the info is written by it.
        unsafe {
            (0..(p.count.unwrap())(self.plugin, is_input))
                .map(|i| {
                    let mut info: clap_audio_port_info_t = std::mem::zeroed();
                    assert!((p.get.unwrap())(self.plugin, i, is_input, &mut info));
                    PortInfo {
                        id: info.id,
                        name: CStr::from_ptr(info.name.as_ptr())
                            .to_string_lossy()
                            .into_owned(),
                        channels: info.channel_count,
                        flags: info.flags,
                        port_type: if info.port_type.is_null() {
                            String::new()
                        } else {
                            CStr::from_ptr(info.port_type)
                                .to_string_lossy()
                                .into_owned()
                        },
                        in_place_pair: info.in_place_pair,
                    }
                })
                .collect()
        }
    }

    /// How many note ports on one side (0 when the device offers no `note-ports`).
    pub fn note_ports(&self, is_input: bool) -> u32 {
        self.ext::<clap_plugin_note_ports_t>(CLAP_EXT_NOTE_PORTS)
            // SAFETY: as above.
            .map_or(0, |n| unsafe { (n.count.unwrap())(self.plugin, is_input) })
    }

    /// Asks for a main bus `channels` wide (`configurable-audio-ports`), before `activate`; whether
    /// the device took it.
    pub fn configure_main(&mut self, channels: u32) -> bool {
        let Some(c): Option<&clap_plugin_configurable_audio_ports_t> =
            self.ext(CLAP_EXT_CONFIGURABLE_AUDIO_PORTS)
        else {
            return false;
        };
        let requests = [true, false].map(|is_input| clap_audio_port_configuration_request {
            is_input,
            port_index: 0,
            channel_count: channels,
            port_type: std::ptr::null(),
            port_details: std::ptr::null(),
        });
        // SAFETY: as above; the requests are live for the call.
        unsafe { (c.apply_configuration.unwrap())(self.plugin, requests.as_ptr(), 2) }
    }

    /// The latency the device reports, samples.
    pub fn latency(&self) -> u32 {
        self.ext::<clap_plugin_latency_t>(CLAP_EXT_LATENCY)
            // SAFETY: as above.
            .map_or(0, |l| unsafe { (l.get.unwrap())(self.plugin) })
    }

    /// The tail the device reports, samples (`u32::MAX` infinite); `None` without `clap.tail`.
    pub fn tail(&self) -> Option<u32> {
        self.ext::<clap_plugin_tail_t>(CLAP_EXT_TAIL)
            // SAFETY: as above.
            .map(|t| unsafe { (t.get.unwrap())(self.plugin) })
    }

    /// The gain reduction now, dB; `None` for a device that reports none (`gain-reduction/1`'s `has`).
    pub fn gain_reduction_db(&self) -> Option<f32> {
        let g: &zonus_clap_ext::clap_plugin_zonus_gain_reduction_t =
            self.ext(zonus_clap_ext::id::GAIN_REDUCTION.to_bytes_with_nul())?;
        // SAFETY: as above.
        unsafe { (g.has.unwrap())(self.plugin).then(|| (g.get_db.unwrap())(self.plugin)) }
    }

    /// Whether the device listens to input port `port` (`sidechain/1`; port 0 is the main bus).
    pub fn sidechain_in_use(&self, port: u32) -> bool {
        self.ext::<zonus_clap_ext::clap_plugin_zonus_sidechain_t>(
            zonus_clap_ext::id::SIDECHAIN.to_bytes_with_nul(),
        )
        // SAFETY: as above.
        .is_some_and(|s| unsafe { (s.in_use.unwrap())(self.plugin, port) })
    }

    fn mini(&self) -> Option<&zonus_clap_ext::clap_plugin_zonus_mini_view_t> {
        self.ext(zonus_clap_ext::id::MINI_VIEW.to_bytes_with_nul())
    }

    /// Whether the device has a mini view (`mini-view/1`'s `has`; false without the extension).
    pub fn mini_view_has(&self) -> bool {
        // SAFETY: as above.
        self.mini()
            .is_some_and(|m| unsafe { (m.has.unwrap())(self.plugin) })
    }

    /// Whether its mini view moves with the audio.
    pub fn mini_view_is_live(&self) -> bool {
        // SAFETY: as above.
        self.mini()
            .is_some_and(|m| unsafe { (m.is_live.unwrap())(self.plugin) })
    }

    /// The mini view drawn `width` x `height` over `background_argb`: B, G, R, A bytes, straight
    /// alpha, rows of `width * 4`; `None` when the device drew nothing.
    pub fn mini_view_render(
        &self,
        width: u32,
        height: u32,
        background_argb: u32,
    ) -> Option<Vec<u8>> {
        let m = self.mini()?;
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        // SAFETY: as above; the buffer holds `height` rows of `width * 4` bytes.
        unsafe {
            (m.render.unwrap())(
                self.plugin,
                pixels.as_mut_ptr(),
                width,
                height,
                width * 4,
                background_argb,
            )
        }
        .then_some(pixels)
    }

    /// The handle at (x, y) of the mini view at `width` x `height`, -1 for none.
    pub fn mini_view_handle_at(&self, width: u32, height: u32, x: i32, y: i32) -> i32 {
        // SAFETY: as above.
        self.mini().map_or(-1, |m| unsafe {
            (m.handle_at.unwrap())(self.plugin, width, height, x, y)
        })
    }

    /// What dragging `handle` to (x, y) sets: (key, plain value) pairs, at most 16.
    pub fn mini_view_drag_to(
        &self,
        handle: i32,
        width: u32,
        height: u32,
        x: i32,
        y: i32,
    ) -> Vec<(String, f64)> {
        let Some(m) = self.mini() else {
            return Vec::new();
        };
        let mut keys = [std::ptr::null(); 16];
        let mut values = [0.0f64; 16];
        // SAFETY: as above; room for 16 of each, and the keys stay valid until the next drag.
        unsafe {
            let n = (m.drag_to.unwrap())(
                self.plugin,
                handle,
                width,
                height,
                x,
                y,
                keys.as_mut_ptr(),
                values.as_mut_ptr(),
                16,
            );
            (0..n as usize)
                .map(|i| {
                    (
                        CStr::from_ptr(keys[i]).to_string_lossy().into_owned(),
                        values[i],
                    )
                })
                .collect()
        }
    }

    /// The host's theme changes to `json`: the revision moves and the device is told
    /// (`theme/1`'s `changed`). False when this instance's host gives no theme.
    pub fn set_host_theme(&mut self, json: &str) -> bool {
        if !self.host.set_theme(json) {
            return false;
        }
        let t: Option<&zonus_clap_ext::clap_plugin_zonus_theme_t> =
            self.ext(zonus_clap_ext::id::THEME.to_bytes_with_nul());
        if let Some(changed) = t.and_then(|t| t.changed) {
            // SAFETY: a live plugin, on its main thread.
            unsafe { changed(self.plugin) };
        }
        true
    }
}
