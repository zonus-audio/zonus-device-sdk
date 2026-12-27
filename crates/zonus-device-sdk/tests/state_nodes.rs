//! The saved state: its JSON form, what is refused, and what a device keeps beyond its parameters
//! (the IR player's impulse), read and written by an editor through its context.

use std::cell::RefCell;

use zonus_device_sdk::json::{Value, json};
use zonus_device_sdk::{
    DeviceDef, EditorContext, EditorFactory, EditorHandle, ParamSpec, Parent, State, StateError,
};
use zonus_device_testkit::{Instance, Library};

thread_local! {
    /// The editor context the test editor was last opened with, on this thread.
    static OPENED: RefCell<Option<EditorContext>> = const { RefCell::new(None) };
}

/// The `seq` of the state's `impulse`.
pub fn seq_of(state: &State) -> Option<u64> {
    state.extra.get("impulse")?.get("seq")?.as_u64()
}

pub fn impulse(seq: u64) -> Value {
    json!({ "seq": seq, "name": "a <b> & \"c\" \u{17D}.wav" })
}

/// An editor that opens nothing and keeps the context it was given, to edit through.
pub struct KeepContext;

impl EditorFactory for KeepContext {
    fn size(&self) -> (u32, u32) {
        (100, 100)
    }
    fn open(
        &self,
        context: EditorContext,
        _: Parent,
        _: (u32, u32),
    ) -> Result<Box<dyn EditorHandle>, String> {
        OPENED.set(Some(context));
        struct Handle;
        impl EditorHandle for Handle {
            fn resize(&mut self, _: u32, _: u32) {}
            fn show(&mut self) {}
            fn hide(&mut self) {}
        }
        Ok(Box::new(Handle))
    }
}
pub static KEEP: KeepContext = KeepContext;

static PARAMS: [ParamSpec; 2] = [
    ParamSpec::float("mix", "Mix", 0.0, 1.0, 0.25),
    ParamSpec::float("gain", "Gain", -12.0, 12.0, 0.0).with_step(0.1),
];

/// A device with nothing but that editor and two parameters.
pub static DEF: DeviceDef = DeviceDef {
    id: "teststatenodes",
    name: "Test State Nodes",
    category: "Utility",
    features: &["audio-effect", "stereo"],
    params: &PARAMS,
    editor: Some(&KEEP),
    ..DeviceDef::DEFAULTS
};

pub fn library() -> Library {
    Library::from_entry(&crate::clap_entry).unwrap()
}

pub fn instance(lib: &Library, id: &str) -> Instance {
    lib.create(&zonus_device_sdk::plugin_id(id)).unwrap()
}

/// The instance's editor context, through `clap.gui` as a host opens an editor.
pub fn editor(i: &mut Instance) -> EditorContext {
    assert!(i.open_editor(std::ptr::NonNull::<u8>::dangling().as_ptr().cast()));
    OPENED.take().expect("the factory opened the editor")
}

fn saved(i: &Instance) -> State {
    State::from_bytes(&i.save_state()).unwrap()
}

#[test]
fn a_state_is_one_json_object_in_the_documented_form() {
    let mut s = State::new("irplayer");
    s.parameters.insert("mix".into(), 0.5);
    s.parameters.insert("broken".into(), f64::NAN);
    assert_eq!(
        String::from_utf8(s.to_bytes()).unwrap(),
        r#"{"format":"zonus-device-state","version":1,"device":"irplayer","parameters":{"mix":0.5},"extra":{}}"#
    );
    s.parameters.remove("broken");
    s.extra.insert("impulse".into(), impulse(4));
    assert_eq!(State::from_bytes(&s.to_bytes()).unwrap(), s);
}

#[test]
fn every_value_comes_back_to_the_bit() {
    let mut bits = 0x9E37_79B9_7F4A_7C15u64;
    let mut s = State::new("x");
    for i in 0..20_000 {
        bits ^= bits << 13;
        bits ^= bits >> 7;
        bits ^= bits << 17;
        let v = f64::from_bits(bits);
        if v.is_finite() {
            s.parameters.insert(format!("p{i}"), v);
        }
    }
    let back = State::from_bytes(&s.to_bytes()).unwrap();
    for (key, v) in &s.parameters {
        assert_eq!(back.parameters[key].to_bits(), v.to_bits(), "{v:e}");
    }
}

#[test]
fn what_is_not_a_state_of_this_device_is_refused_with_the_reason() {
    let text = |s: &str| State::from_bytes_for("x", s.as_bytes());
    for bad in [
        "",
        "not a state",
        "[]",
        "{}",
        r#"{"format":"zonus-fx-chain","version":1,"device":"x"}"#,
        r#"{"format":"zonus-device-state","device":"x"}"#,
        r#"{"format":"zonus-device-state","version":0,"device":"x"}"#,
        r#"{"format":"zonus-device-state","version":1}"#,
        r#"{"format":"zonus-device-state","version":1,"device":"x","parameters":[]}"#,
        r#"{"format":"zonus-device-state","version":1,"device":"x","parameters":{"a":"1"}}"#,
        r#"{"format":"zonus-device-state","version":1,"device":"x"} and more"#,
    ] {
        assert_eq!(text(bad), Err(StateError::NotAState), "{bad}");
    }
    assert_eq!(
        text(r#"{"format":"zonus-device-state","version":7,"device":"x"}"#),
        Err(StateError::Newer(7))
    );
    let other = text(r#"{"format":"zonus-device-state","version":1,"device":"y"}"#);
    assert_eq!(other, Err(StateError::OtherDevice("y".into())));
    assert_eq!(
        text(r#"{"format":"zonus-device-state","version":1,"device":"x"}"#),
        Ok(State::new("x"))
    );

    // A refused state leaves the device as it was.
    let lib = library();
    let mut i = instance(&lib, "teststatenodes");
    let ctx = editor(&mut i);
    ctx.set(0, 0.75);
    ctx.set_extra("impulse", impulse(1));
    let before = saved(&i);
    assert!(!i.load_state(b"not a state"));
    assert!(!i.load_state(&State::new("gain").to_bytes()));
    assert_eq!(saved(&i), before);
}

#[test]
fn a_missing_parameter_takes_its_default_and_an_unknown_one_is_ignored() {
    let lib = library();
    let mut i = instance(&lib, "teststatenodes");
    editor(&mut i).set(0, 0.75);
    let mut s = State::new("teststatenodes");
    s.parameters.insert("gain".into(), 1.26);
    s.parameters.insert("unknown".into(), 3.0);
    assert!(i.load_state(&s.to_bytes()));
    let now = saved(&i);
    assert_eq!(now.value("mix"), Some(0.25));
    assert_eq!(now.value("gain"), Some(f64::from(1.3f32)));
    assert_eq!(now.value("unknown"), None);
}

#[test]
fn what_an_editor_keeps_beyond_the_parameters_is_saved_loaded_and_marks_the_state_dirty() {
    let lib = library();
    let mut i = instance(&lib, "teststatenodes");
    let ctx = editor(&mut i);
    assert_eq!(ctx.extra("impulse"), None);
    let dirty = i.host_calls().dirty;
    ctx.set_extra("impulse", impulse(9));
    ctx.edit_extra([("model", Some("B".into())), ("nothing", None)]);
    assert_eq!(i.host_calls().dirty, dirty + 2, "once for each edit");
    assert_eq!(ctx.extra("impulse"), Some(impulse(9)));

    let blob = i.save_state();
    assert_eq!(seq_of(&State::from_bytes(&blob).unwrap()), Some(9));
    let mut j = instance(&lib, "teststatenodes");
    assert!(j.load_state(&blob));
    let ctx2 = editor(&mut j);
    assert_eq!(ctx2.extra("impulse"), Some(impulse(9)));
    assert_eq!(ctx2.extra("model"), Some("B".into()));
    ctx2.edit_extra([("impulse", None)]);
    assert_eq!(ctx2.extra("impulse"), None);
    assert!(j.load_state(&State::new("teststatenodes").to_bytes()));
    assert_eq!(ctx2.extra("model"), None, "a load replaces what was there");
}
