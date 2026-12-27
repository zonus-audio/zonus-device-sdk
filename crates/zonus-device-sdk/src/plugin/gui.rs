//! `clap.gui`: an embedded editor, one parent at a time.

use super::*;

// --- gui ---------------------------------------------------------------------------------------

/// A line on stderr about the editor's life, when `ZONUS_TRACE_GUI` is set: what a host asked of it.
fn trace_gui(what: &str) {
    if std::env::var_os("ZONUS_TRACE_GUI").is_some() {
        eprintln!("zonus-device gui: {what}");
    }
}

/// The editor's state between the host's calls: embedded only, one parent at a time.
#[derive(Default)]
pub(super) struct Gui {
    created: bool,
    size: Option<(u32, u32)>,
    editor: Option<Box<dyn EditorHandle>>,
}

pub(super) static GUI: clap_plugin_gui_t = clap_plugin_gui_t {
    is_api_supported: Some(gui_is_api_supported),
    get_preferred_api: Some(gui_get_preferred_api),
    create: Some(gui_create),
    destroy: Some(gui_destroy),
    set_scale: Some(gui_set_scale),
    get_size: Some(gui_get_size),
    can_resize: Some(gui_can_resize),
    get_resize_hints: Some(gui_get_resize_hints),
    adjust_size: Some(gui_adjust_size),
    set_size: Some(gui_set_size),
    set_parent: Some(gui_set_parent),
    set_transient: Some(gui_set_transient),
    suggest_title: Some(gui_suggest_title),
    show: Some(gui_show),
    hide: Some(gui_hide),
};

/// The window API this platform embeds with.
const fn native_api() -> &'static [u8] {
    if cfg!(target_os = "macos") {
        CLAP_WINDOW_API_COCOA
    } else if cfg!(target_os = "windows") {
        CLAP_WINDOW_API_WIN32
    } else {
        CLAP_WINDOW_API_X11
    }
}

unsafe extern "C" fn gui_is_api_supported(
    _: *const clap_plugin_t,
    api: *const c_char,
    floating: bool,
) -> bool {
    !floating && !api.is_null() && unsafe { CStr::from_ptr(api) } == cstr(native_api())
}

unsafe extern "C" fn gui_get_preferred_api(
    _: *const clap_plugin_t,
    api: *mut *const c_char,
    floating: *mut bool,
) -> bool {
    if api.is_null() || floating.is_null() {
        return false;
    }
    unsafe {
        *api = native_api().as_ptr().cast();
        *floating = false;
    }
    true
}

unsafe extern "C" fn gui_create(
    p: *const clap_plugin_t,
    api: *const c_char,
    floating: bool,
) -> bool {
    if !unsafe { gui_is_api_supported(p, api, floating) } {
        return false;
    }
    let pl = unsafe { from(p) };
    let Some(factory) = pl.entry.def.editor else {
        return false;
    };
    let mut gui = pl.gui.lock().unwrap_or_else(|e| e.into_inner());
    gui.created = true;
    gui.size = Some(factory.size());
    true
}

unsafe extern "C" fn gui_destroy(p: *const clap_plugin_t) {
    trace_gui("destroy");
    let pl = unsafe { from(p) };
    let mut gui = pl.gui.lock().unwrap_or_else(|e| e.into_inner());
    // The editor goes before anything it reads.
    gui.editor = None;
    *gui = Gui::default();
}

/// The platform scales its own views (baseview reads the screen), so the host's scale is not ours.
unsafe extern "C" fn gui_set_scale(_: *const clap_plugin_t, _: f64) -> bool {
    false
}

unsafe extern "C" fn gui_get_size(
    p: *const clap_plugin_t,
    width: *mut u32,
    height: *mut u32,
) -> bool {
    let pl = unsafe { from(p) };
    let Some((w, h)) = pl.gui.lock().unwrap_or_else(|e| e.into_inner()).size else {
        return false;
    };
    if width.is_null() || height.is_null() {
        return false;
    }
    unsafe {
        *width = w;
        *height = h;
    }
    true
}

/// The editor resizes with its window, as every device view does: its controls are laid at fixed
/// sizes and the rest goes to the plot, so a host's window may give it whatever room it has (the
/// C++ bundle's `DevicePlugin::guiCanResize` says the same, since 2026-10-23). False before
/// `create`, when there is no editor yet.
unsafe extern "C" fn gui_can_resize(p: *const clap_plugin_t) -> bool {
    let pl = unsafe { from(p) };
    pl.gui.lock().unwrap_or_else(|e| e.into_inner()).created
}

unsafe extern "C" fn gui_get_resize_hints(
    _: *const clap_plugin_t,
    _: *mut clap_gui_resize_hints_t,
) -> bool {
    false
}

unsafe extern "C" fn gui_adjust_size(_: *const clap_plugin_t, _: *mut u32, _: *mut u32) -> bool {
    true
}

unsafe extern "C" fn gui_set_size(p: *const clap_plugin_t, width: u32, height: u32) -> bool {
    trace_gui(&format!("set_size({width}, {height})"));
    let pl = unsafe { from(p) };
    let mut gui = pl.gui.lock().unwrap_or_else(|e| e.into_inner());
    gui.size = Some((width, height));
    if let Some(editor) = gui.editor.as_mut() {
        editor.resize(width, height);
    }
    true
}

unsafe extern "C" fn gui_set_parent(p: *const clap_plugin_t, window: *const clap_window_t) -> bool {
    trace_gui("set_parent");
    let pl = unsafe { from(p) };
    let (Some(factory), Some(window)) = (pl.entry.def.editor, unsafe { window.as_ref() }) else {
        return false;
    };
    let mut gui = pl.gui.lock().unwrap_or_else(|e| e.into_inner());
    let Some(size) = gui.size.filter(|_| gui.created) else {
        return false;
    };
    // SAFETY: the union member read is the one the window's api names, which `create` checked.
    let parent = unsafe {
        if cfg!(target_os = "macos") {
            Parent::Cocoa(window.__bindgen_anon_1.cocoa)
        } else if cfg!(target_os = "windows") {
            Parent::Win32(window.__bindgen_anon_1.win32)
        } else {
            #[allow(clippy::unnecessary_cast)] // c_ulong is 32 bits on 32-bit targets
            Parent::X11(window.__bindgen_anon_1.x11 as u64)
        }
    };
    match factory.open(EditorContext::new(pl.shared.clone()), parent, size) {
        Ok(editor) => {
            gui.editor = Some(editor);
            true
        }
        Err(e) => {
            eprintln!("zonus: {}: the editor did not open: {e}", pl.entry.def.id);
            false
        }
    }
}

unsafe extern "C" fn gui_set_transient(_: *const clap_plugin_t, _: *const clap_window_t) -> bool {
    false
}

unsafe extern "C" fn gui_suggest_title(_: *const clap_plugin_t, _: *const c_char) {}

unsafe extern "C" fn gui_show(p: *const clap_plugin_t) -> bool {
    trace_gui("show");
    let pl = unsafe { from(p) };
    match pl
        .gui
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .editor
        .as_mut()
    {
        Some(editor) => {
            editor.show();
            true
        }
        None => false,
    }
}

unsafe extern "C" fn gui_hide(p: *const clap_plugin_t) -> bool {
    let pl = unsafe { from(p) };
    match pl
        .gui
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .editor
        .as_mut()
    {
        Some(editor) => {
            editor.hide();
            true
        }
        None => false,
    }
}
