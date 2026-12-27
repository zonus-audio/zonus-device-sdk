//! A device's saved state: one JSON object, the same for every host.
//!
//! ```json
//! {"format":"zonus-device-state","version":1,"device":"irplayer","parameters":{"mix":0.5},"extra":{}}
//! ```
//!
//! `parameters` holds plain values by parameter key; a key the device does not know is ignored and
//! a missing one takes its default. `extra` holds what a device keeps beyond its parameters, under
//! names each device documents. A state for another device, or of a higher version, is refused.

use std::collections::BTreeMap;
use std::fmt;

use serde_json::{Map, Value};

const FORMAT: &str = "zonus-device-state";

/// The version this build writes and the newest it reads.
pub const STATE_VERSION: u64 = 1;

/// What a device keeps beyond its parameters, by name.
pub type Extra = Map<String, Value>;

/// What a state holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The registry id of the device it belongs to.
    pub device: String,
    /// Plain values by parameter key.
    pub parameters: BTreeMap<String, f64>,
    pub extra: Extra,
}

/// Why a state was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateError {
    /// Not a device state at all, or a damaged one.
    NotAState,
    /// Written by a newer build, at this version.
    Newer(u64),
    /// The state of the device named.
    OtherDevice(String),
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateError::NotAState => write!(f, "this is not a Zonus device state"),
            StateError::Newer(version) => write!(
                f,
                "this state has version {version} and the device reads up to {STATE_VERSION}: a newer Zonus saved it"
            ),
            StateError::OtherDevice(device) => {
                write!(f, "this state belongs to the device \"{device}\"")
            }
        }
    }
}

impl std::error::Error for StateError {}

impl State {
    /// An empty state of `device`: every parameter at its default, nothing beyond them.
    pub fn new(device: &str) -> State {
        State {
            device: device.to_owned(),
            ..State::default()
        }
    }

    /// The value of parameter `key`, when the state gives it.
    pub fn value(&self, key: &str) -> Option<f64> {
        self.parameters.get(key).copied()
    }

    /// The state as it is saved. A value that is not finite has no JSON form and is left out.
    pub fn to_bytes(&self) -> Vec<u8> {
        let parameters: Map<String, Value> = self
            .parameters
            .iter()
            .filter(|(_, v)| v.is_finite())
            .map(|(k, v)| (k.clone(), Value::from(*v)))
            .collect();
        // The format's name comes first, so a file says what it is at its first bytes.
        format!(
            "{{\"format\":\"{FORMAT}\",\"version\":{STATE_VERSION},\"device\":{},\"parameters\":{},\"extra\":{}}}",
            Value::from(self.device.as_str()),
            Value::Object(parameters),
            serde_json::to_string(&self.extra).expect("a JSON object"),
        )
        .into_bytes()
    }

    /// Reads a saved state of any device.
    pub fn from_bytes(bytes: &[u8]) -> Result<State, StateError> {
        let Ok(Value::Object(mut root)) = serde_json::from_slice(bytes) else {
            return Err(StateError::NotAState);
        };
        if root.get("format").and_then(Value::as_str) != Some(FORMAT) {
            return Err(StateError::NotAState);
        }
        match root.get("version").and_then(Value::as_u64) {
            Some(1..=STATE_VERSION) => {}
            Some(newer) if newer > STATE_VERSION => return Err(StateError::Newer(newer)),
            _ => return Err(StateError::NotAState),
        }
        let Some(Value::String(device)) = root.remove("device") else {
            return Err(StateError::NotAState);
        };
        let mut object = |key| match root.remove(key) {
            None => Ok(Map::new()),
            Some(Value::Object(map)) => Ok(map),
            Some(_) => Err(StateError::NotAState),
        };
        let parameters = object("parameters")?
            .into_iter()
            .map(|(key, value)| Some((key, value.as_f64()?)))
            .collect::<Option<_>>()
            .ok_or(StateError::NotAState)?;
        Ok(State {
            device,
            parameters,
            extra: object("extra")?,
        })
    }

    /// Reads a saved state of `device`; another device's is refused.
    pub fn from_bytes_for(device: &str, bytes: &[u8]) -> Result<State, StateError> {
        let state = State::from_bytes(bytes)?;
        if state.device == device {
            Ok(state)
        } else {
            Err(StateError::OtherDevice(state.device))
        }
    }
}
