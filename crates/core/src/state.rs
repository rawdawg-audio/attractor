//! The versioned, host-independent state and preset documents (TDD §9).
//!
//! One canonical UTF-8 JSON document is the CLAP state and both VST3 state
//! streams:
//!
//! ```json
//! {
//!   "kind": "attractor-state",
//!   "version": 1,
//!   "params": { "model": 1, "mode": 1, "dynamics": 0.9142857142857143, … all 14 keys, plain units … }
//! }
//! ```
//!
//! A `.attractorpreset` file wraps the same patch with a name and an
//! optional description under its own kind, `attractor-preset`.
//!
//! A document holds the patch and nothing else: no notes, trajectories,
//! phases, controller values, meters or editor geometry.
//!
//! Version 1 is strict. A document is accepted only if it is at most 64 KiB
//! of valid JSON with exactly the expected keys (no unknown, missing or
//! duplicate key at any level), the right `kind` and `version`, and all
//! fourteen parameters present as finite numbers inside their ranges, whole
//! where the parameter is discrete. Nothing is clamped, rounded or
//! defaulted. Loading is transactional: the whole document is validated
//! into a new value before anything is applied, so a rejected document
//! changes nothing.

use crate::params::{ParamId, ParamValues, DESCRIPTORS, PARAM_COUNT};
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use std::fmt;
use std::fmt::Write as _;

/// `kind` of a state document.
pub const STATE_KIND: &str = "attractor-state";
/// `kind` of a preset document.
pub const PRESET_KIND: &str = "attractor-preset";
/// Current and only schema version.
pub const STATE_VERSION: u64 = 1;
/// Largest accepted document in bytes (64 KiB).
pub const MAX_STATE_BYTES: usize = 64 * 1024;
/// Preset file extension, without the dot.
pub const PRESET_EXTENSION: &str = "attractorpreset";
/// Longest accepted preset name in UTF-8 bytes.
pub const MAX_NAME_BYTES: usize = 128;
/// Longest accepted preset description in UTF-8 bytes.
pub const MAX_DESCRIPTION_BYTES: usize = 512;

/// Why a document was rejected.
#[derive(Clone, Debug, PartialEq)]
pub enum StateError {
    /// Larger than [`MAX_STATE_BYTES`].
    TooLarge(usize),
    /// Not valid UTF-8 JSON: truncated, malformed, a duplicate key, or a non-finite number.
    Malformed(String),
    /// `kind` is missing or names another document type.
    WrongKind,
    /// `version` is missing, not an integer, or not supported by this build.
    UnsupportedVersion,
    /// A required key is absent.
    MissingKey(String),
    /// A key this version does not define.
    UnknownKey(String),
    /// A value of the wrong type, not finite, fractional where it must be
    /// whole, or outside its range.
    BadValue(String),
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateError::TooLarge(n) => write!(f, "document is {n} bytes; the limit is {MAX_STATE_BYTES}"),
            StateError::Malformed(e) => write!(f, "not a valid document: {e}"),
            StateError::WrongKind => write!(f, "not an Attractor document of the expected kind"),
            StateError::UnsupportedVersion => write!(f, "unsupported document version (this build reads version {STATE_VERSION})"),
            StateError::MissingKey(k) => write!(f, "`{k}` is missing"),
            StateError::UnknownKey(k) => write!(f, "`{k}` is not part of version {STATE_VERSION}"),
            StateError::BadValue(k) => write!(f, "`{k}` has the wrong type or is out of range"),
        }
    }
}

impl std::error::Error for StateError {}

/// A JSON value that refuses duplicate object keys while it is parsed, so
/// a document cannot mean two things depending on which duplicate wins.
#[derive(Clone, Debug, PartialEq)]
enum J {
    Null,
    Bool(bool),
    /// A number written as an integer token.
    Int(f64),
    /// Any other finite number.
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    fn get(&self, key: &str) -> Option<&J> {
        match self {
            J::Obj(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

struct JVisitor;

impl<'de> Visitor<'de> for JVisitor {
    type Value = J;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_bool<E>(self, v: bool) -> Result<J, E> {
        Ok(J::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<J, E> {
        Ok(J::Int(v as f64))
    }
    fn visit_u64<E>(self, v: u64) -> Result<J, E> {
        Ok(J::Int(v as f64))
    }
    fn visit_f64<E: de::Error>(self, v: f64) -> Result<J, E> {
        if v.is_finite() {
            Ok(J::Num(v))
        } else {
            Err(E::custom("non-finite number"))
        }
    }
    fn visit_str<E>(self, v: &str) -> Result<J, E> {
        Ok(J::Str(v.to_owned()))
    }
    fn visit_string<E>(self, v: String) -> Result<J, E> {
        Ok(J::Str(v))
    }
    fn visit_unit<E>(self) -> Result<J, E> {
        Ok(J::Null)
    }
    fn visit_none<E>(self) -> Result<J, E> {
        Ok(J::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<J, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = seq.next_element::<J>()? {
            out.push(v);
        }
        Ok(J::Arr(out))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<J, A::Error> {
        let mut out: Vec<(String, J)> = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !seen.insert(key.clone()) {
                return Err(de::Error::custom(format!("duplicate key `{key}`")));
            }
            let value = map.next_value::<J>()?;
            out.push((key, value));
        }
        Ok(J::Obj(out))
    }
}

impl<'de> Deserialize<'de> for J {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<J, D::Error> {
        d.deserialize_any(JVisitor)
    }
}

fn parse(bytes: &[u8]) -> Result<J, StateError> {
    if bytes.len() > MAX_STATE_BYTES {
        return Err(StateError::TooLarge(bytes.len()));
    }
    let j: J = serde_json::from_slice(bytes).map_err(|e| StateError::Malformed(e.to_string()))?;
    match j {
        J::Obj(_) => Ok(j),
        _ => Err(StateError::Malformed("top level is not an object".into())),
    }
}

/// Checks `kind` and `version`, then that the document has exactly the
/// `required` keys plus, at most, the `optional` ones.
fn check_envelope(doc: &J, kind: &str, required: &[&str], optional: &[&str]) -> Result<(), StateError> {
    match doc.get("kind") {
        Some(J::Str(k)) if k == kind => {}
        _ => return Err(StateError::WrongKind),
    }
    match doc.get("version") {
        // An integer token only: `1.0` or `1e0` is not a version.
        Some(J::Int(v)) if *v == STATE_VERSION as f64 => {}
        _ => return Err(StateError::UnsupportedVersion),
    }
    let J::Obj(entries) = doc else { return Err(StateError::Malformed("not an object".into())) };
    for (key, _) in entries {
        if !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {
            return Err(StateError::UnknownKey(key.clone()));
        }
    }
    for key in required {
        if doc.get(key).is_none() {
            return Err(StateError::MissingKey((*key).to_owned()));
        }
    }
    Ok(())
}

/// Reads the `params` object: exactly the fourteen keys, each a finite
/// number inside its range, whole where the parameter is discrete.
fn params_from(doc: &J) -> Result<ParamValues, StateError> {
    let J::Obj(entries) = doc.get("params").ok_or_else(|| StateError::MissingKey("params".into()))? else {
        return Err(StateError::BadValue("params".into()));
    };
    let mut values = [f64::NAN; PARAM_COUNT];
    for (key, value) in entries {
        let id = ParamId::from_key(key).ok_or_else(|| StateError::UnknownKey(format!("params.{key}")))?;
        match value {
            J::Num(n) | J::Int(n) if id.desc().is_valid_plain(*n) => values[id.index()] = crate::params::flush_tiny(*n),
            _ => return Err(StateError::BadValue(format!("params.{key}"))),
        }
    }
    for d in DESCRIPTORS.iter() {
        if values[d.id.index()].is_nan() {
            return Err(StateError::MissingKey(format!("params.{}", d.key)));
        }
    }
    Ok(ParamValues(values))
}

/// Shortest text that parses back to exactly `v` (finite values only).
fn number(v: f64) -> String {
    serde_json::to_string(&v).unwrap_or_else(|_| "0.0".into())
}

/// The text of one parameter value: a whole number for discrete
/// parameters, the shortest exact decimal otherwise.
fn param_text(id: ParamId, v: f64) -> String {
    if id.desc().is_stepped() {
        format!("{}", v as i64)
    } else {
        number(v)
    }
}

fn write_params(out: &mut String, values: &ParamValues) {
    out.push_str("  \"params\": {\n");
    for (i, d) in DESCRIPTORS.iter().enumerate() {
        let comma = if i + 1 < PARAM_COUNT { "," } else { "" };
        let _ = writeln!(out, "    \"{}\": {}{comma}", d.key, param_text(d.id, values.get(d.id)));
    }
    out.push_str("  }\n");
}

fn json_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

/// Everything a plugin instance persists: the patch.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct PluginState {
    pub params: ParamValues,
}

impl PluginState {
    pub fn new(params: ParamValues) -> PluginState {
        PluginState { params }
    }

    /// The canonical document: fixed key order, parameters in schema order,
    /// shortest exact number text, `\n` line ends. Serializing a parsed
    /// document reproduces these bytes. Allocates; not for the audio thread.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut s = String::with_capacity(1024);
        s.push_str("{\n");
        let _ = writeln!(s, "  \"kind\": \"{STATE_KIND}\",");
        let _ = writeln!(s, "  \"version\": {STATE_VERSION},");
        write_params(&mut s, &self.params);
        s.push_str("}\n");
        s.into_bytes()
    }

    /// Parses and validates a state document. On any error nothing is
    /// returned, so the caller's patch stays as it was.
    pub fn from_bytes(bytes: &[u8]) -> Result<PluginState, StateError> {
        let doc = parse(bytes)?;
        check_envelope(&doc, STATE_KIND, &["kind", "version", "params"], &[])?;
        Ok(PluginState { params: params_from(&doc)? })
    }
}

/// Why a preset name is not acceptable.
pub fn validate_name(name: &str) -> Result<(), StateError> {
    if name.trim().is_empty() || name.len() > MAX_NAME_BYTES || name != name.trim() || name.chars().any(|c| c.is_control()) {
        return Err(StateError::BadValue("name".into()));
    }
    Ok(())
}

/// Why a preset description is not acceptable (empty is fine).
pub fn validate_description(description: &str) -> Result<(), StateError> {
    if description.len() > MAX_DESCRIPTION_BYTES || description.chars().any(|c| c.is_control() && c != '\n') {
        return Err(StateError::BadValue("description".into()));
    }
    Ok(())
}

/// A named patch.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    /// Display name: 1…128 bytes of UTF-8, no control characters, no
    /// leading or trailing whitespace.
    pub name: String,
    /// Optional text, at most 512 bytes of UTF-8; empty when absent.
    pub description: String,
    pub params: ParamValues,
}

impl Preset {
    /// The canonical `.attractorpreset` document. The description is
    /// written only when it is not empty.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut s = String::with_capacity(1024);
        s.push_str("{\n");
        let _ = writeln!(s, "  \"kind\": \"{PRESET_KIND}\",");
        let _ = writeln!(s, "  \"version\": {STATE_VERSION},");
        let _ = writeln!(s, "  \"name\": {},", json_string(&self.name));
        if !self.description.is_empty() {
            let _ = writeln!(s, "  \"description\": {},", json_string(&self.description));
        }
        write_params(&mut s, &self.params);
        s.push_str("}\n");
        s.into_bytes()
    }

    /// Parses and validates a preset document (transactional).
    pub fn from_bytes(bytes: &[u8]) -> Result<Preset, StateError> {
        let doc = parse(bytes)?;
        check_envelope(&doc, PRESET_KIND, &["kind", "version", "name", "params"], &["description"])?;
        let name = match doc.get("name") {
            Some(J::Str(s)) => s.clone(),
            _ => return Err(StateError::BadValue("name".into())),
        };
        validate_name(&name)?;
        let description = match doc.get("description") {
            None => String::new(),
            Some(J::Str(s)) => s.clone(),
            Some(_) => return Err(StateError::BadValue("description".into())),
        };
        validate_description(&description)?;
        Ok(Preset { name, description, params: params_from(&doc)? })
    }
}
