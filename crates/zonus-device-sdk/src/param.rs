//! A device parameter: its stable key, its range and the numbers a host and a saved session agree on.
//!
//! Values are plain (the parameter's own units), as the extension spec decides. A value is held to
//! the precision of an `f32`, which is what the DSP computes with, and reported as the `f64` of it:
//! a host sees `15.848899841308594` for `15.8489`. The range's skew matters only to a control that
//! maps a knob position to a value, so it lives here, in one place, for the editor to use.

/// What a parameter's value means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamKind {
    /// A continuous value (with a step that rounds it).
    Float,
    /// Whole numbers in a range.
    Int,
    /// Whole numbers, an index into a list of labels.
    Choice,
    /// 0 or 1.
    Bool,
}

/// One parameter of a device.
#[derive(Clone, Copy, Debug)]
pub struct ParamSpec {
    /// The stable key a project, a preset and an automation lane refer to. Never changes.
    pub key: &'static str,
    /// What the host shows.
    pub name: &'static str,
    /// The lowest value, and where the steps are counted from.
    pub min: f64,
    pub max: f64,
    pub default: f64,
    /// The rounding interval; 0 for none.
    pub step: f64,
    /// The value at the middle of the knob's travel, when the travel is not linear.
    pub skew_centre: Option<f64>,
    /// The travel's exponent, when it is given outright rather than by the travel's centre; it wins
    /// over `skew_centre`.
    pub skew_factor: Option<f64>,
    pub kind: ParamKind,
    /// Appended to the value's text ("dB", "ms"); empty for none.
    pub unit: &'static str,
    /// A choice's labels, by index; empty for any other kind.
    pub labels: &'static [&'static str],
    /// Whether a host may automate it (`CLAP_PARAM_IS_AUTOMATABLE`); false for a setting an editor
    /// keeps with a preset but a lane never moves (the surround panner's Link).
    pub automatable: bool,
}

impl ParamSpec {
    /// A continuous parameter with a linear travel and no rounding.
    ///
    /// The range is kept as given, so that its steps fall where they are written; the default is
    /// held to `f32`, as every value is.
    pub const fn float(
        key: &'static str,
        name: &'static str,
        min: f64,
        max: f64,
        default: f64,
    ) -> Self {
        Self {
            key,
            name,
            min,
            max,
            default: default as f32 as f64,
            step: 0.0,
            skew_centre: None,
            skew_factor: None,
            automatable: true,
            kind: ParamKind::Float,
            unit: "",
            labels: &[],
        }
    }

    /// A whole-number parameter, `min..=max`.
    pub const fn int(
        key: &'static str,
        name: &'static str,
        min: i32,
        max: i32,
        default: i32,
    ) -> Self {
        Self {
            key,
            name,
            min: min as f64,
            max: max as f64,
            default: default as f64,
            step: 1.0,
            skew_centre: None,
            skew_factor: None,
            automatable: true,
            kind: ParamKind::Int,
            unit: "",
            labels: &[],
        }
    }

    /// A choice among `labels`, the value the index of one.
    pub const fn choice(
        key: &'static str,
        name: &'static str,
        labels: &'static [&'static str],
        default: i32,
    ) -> Self {
        Self {
            key,
            name,
            min: 0.0,
            max: (labels.len() - 1) as f64,
            default: default as f64,
            step: 1.0,
            skew_centre: None,
            skew_factor: None,
            automatable: true,
            kind: ParamKind::Choice,
            unit: "",
            labels,
        }
    }

    /// A switch, 0 or 1: stepped, shown as "On" and "Off".
    pub const fn bool(key: &'static str, name: &'static str, default: bool) -> Self {
        Self {
            key,
            name,
            min: 0.0,
            max: 1.0,
            default: if default { 1.0 } else { 0.0 },
            step: 1.0,
            skew_centre: None,
            skew_factor: None,
            automatable: true,
            kind: ParamKind::Bool,
            unit: "",
            labels: &[],
        }
    }

    pub const fn with_step(mut self, step: f64) -> Self {
        self.step = step;
        self
    }

    pub const fn with_skew_centre(mut self, centre: f64) -> Self {
        self.skew_centre = Some(centre as f32 as f64);
        self
    }

    /// Saved with a preset and the state, never automated ([`ParamSpec::automatable`]).
    pub const fn not_automatable(mut self) -> Self {
        self.automatable = false;
        self
    }

    /// The travel's exponent given outright (below 1 stretches the low end).
    pub const fn with_skew(mut self, skew: f64) -> Self {
        self.skew_factor = Some(skew as f32 as f64);
        self
    }

    pub const fn with_unit(mut self, unit: &'static str) -> Self {
        self.unit = unit;
        self
    }

    /// `v` clamped into the range and rounded to the step, as a host's value becomes the device's.
    /// A whole number is the nearest one, a half going to the even; a switch is on from 0.5.
    pub fn sanitise(&self, v: f64) -> f64 {
        if v.is_nan() {
            return self.default;
        }
        let v = match self.kind {
            ParamKind::Bool => return if v >= 0.5 { 1.0 } else { 0.0 },
            ParamKind::Int | ParamKind::Choice => v.round_ties_even(),
            ParamKind::Float if self.step > 0.0 => {
                self.min + ((v - self.min) / self.step).round() * self.step
            }
            ParamKind::Float => v,
        };
        f64::from(v.clamp(self.min, self.max) as f32)
    }

    /// The exponent of the knob's travel: 1 for linear, below 1 where the low end is stretched.
    pub fn skew(&self) -> f64 {
        if let Some(k) = self.skew_factor {
            return k;
        }
        match self.skew_centre {
            Some(c) if c > self.min && c < self.max => {
                0.5f64.ln() / ((c - self.min) / (self.max - self.min)).ln()
            }
            _ => 1.0,
        }
    }

    /// A value as a position along the knob's travel, 0..=1.
    pub fn to_norm(&self, v: f64) -> f64 {
        let p = ((v - self.min) / (self.max - self.min)).clamp(0.0, 1.0);
        let k = self.skew();
        if k == 1.0 { p } else { p.powf(k) }
    }

    /// A position along the knob's travel, 0..=1, as a value (not yet rounded to the step).
    pub fn from_norm(&self, n: f64) -> f64 {
        let n = n.clamp(0.0, 1.0);
        let k = self.skew();
        let p = if k == 1.0 { n } else { n.powf(1.0 / k) };
        self.min + p * (self.max - self.min)
    }

    /// The value as text, with its unit.
    pub fn text(&self, v: f64) -> String {
        if self.kind == ParamKind::Bool {
            return if v >= 0.5 { "On" } else { "Off" }.to_string();
        }
        if self.kind == ParamKind::Choice {
            return self
                .labels
                .get(v.round().max(0.0) as usize)
                .map_or_else(String::new, |l| (*l).to_string());
        }
        let decimals = if self.kind != ParamKind::Float || self.step >= 1.0 {
            0
        } else {
            2
        };
        if self.unit.is_empty() {
            format!("{v:.decimals$}")
        } else {
            format!("{v:.decimals$} {}", self.unit)
        }
    }

    /// A value from text typed by the user, the unit ignored; `None` when it is not a number.
    pub fn parse(&self, text: &str) -> Option<f64> {
        let t = text.trim();
        if self.kind == ParamKind::Bool {
            return match t.to_ascii_lowercase().as_str() {
                "on" | "true" | "yes" | "1" => Some(1.0),
                "off" | "false" | "no" | "0" => Some(0.0),
                _ => None,
            };
        }
        if self.kind == ParamKind::Choice {
            return self
                .labels
                .iter()
                .position(|l| l.eq_ignore_ascii_case(t))
                .map(|i| i as f64);
        }
        let t = t.strip_suffix(self.unit).unwrap_or(t).trim();
        t.parse::<f64>().ok().map(|v| self.sanitise(v))
    }
}

/// The CLAP id of the parameter with `key`: FNV-1a over its UTF-8 bytes, 32 bits.
/// A host's automation and saved sessions refer to it, so it never changes.
pub const fn param_id(key: &str) -> u32 {
    let bytes = key.as_bytes();
    let mut h: u32 = 2166136261;
    let mut i = 0;
    while i < bytes.len() {
        h ^= bytes[i] as u32;
        h = h.wrapping_mul(16777619);
        i += 1;
    }
    if h == u32::MAX { u32::MAX - 1 } else { h }
}
