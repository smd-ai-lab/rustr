use serde::Serialize;

use crate::{Error, Result};

/// A record printed by the CLI: one text line, or JSON.
pub trait Row: Serialize {
    fn text(&self) -> String;
}

fn json<T: Serialize + ?Sized>(v: &T) -> Result<String> {
    serde_json::to_string(v).map_err(|e| Error::Internal(e.to_string()))
}

pub fn one<T: Row>(as_json: bool, item: &T) -> Result<String> {
    if as_json { json(item) } else { Ok(item.text()) }
}

pub fn many<T: Row>(as_json: bool, items: &[T]) -> Result<String> {
    if as_json {
        json(items)
    } else {
        Ok(items.iter().map(Row::text).collect::<Vec<_>>().join("\n"))
    }
}

pub fn removed(as_json: bool, id: i64) -> Result<String> {
    if as_json {
        json(&serde_json::json!({ "removed": id }))
    } else {
        Ok(format!("removed {id}"))
    }
}

/// 1 to 64 characters of `[a-z0-9_-]`. Used for user logins and repository names.
pub fn validate_slug(what: &str, s: &str) -> Result<()> {
    let ok = (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "{what} `{s}` is invalid: use 1 to 64 characters of a-z 0-9 _ -"
        )))
    }
}
