//! camelCase -> snake_case for the top-level argument keys, mirroring the
//! conversion Tauri's `invoke` performs between the window and Rust commands.
//! Only the top level is rewritten: nested objects (Settings, Spec, Options,
//! Restore, ...) are typed structs whose keys already match their Rust fields.

use serde_json::{Map, Value};

pub fn snake_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 4);
    for (i, c) in input.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

pub fn snake_keys(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for (key, val) in map {
                out.insert(snake_case(key), val.clone());
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}
