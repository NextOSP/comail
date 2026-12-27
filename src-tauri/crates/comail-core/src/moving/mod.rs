//! Moving a computer's data to a server: see [`comail_protocol::moving`] for
//! the steps. [`local`] is the computer's side, [`server`] the server's.

pub mod local;
pub mod server;

use crate::error::Result;
use comail_protocol::moving::canonical;
use comail_protocol::secret::Secret;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, Params};
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

type Row = Map<String, Value>;

/// SHA-256 (hex) of the canonical JSON.
pub fn digest<T: Serialize>(value: &T) -> Result<String> {
    Ok(hex(&Sha256::digest(canonical(value)?)))
}

/// Shows that someone has the same secrets, without the secrets.
pub fn secrets_proof(nonce: &Secret, values: &BTreeMap<String, Secret>) -> Result<String> {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, nonce.expose().as_bytes());
    Ok(hex(ring::hmac::sign(&key, &canonical(values)?).as_ref()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whole rows as JSON. None of the tables moved holds bytes.
fn rows(conn: &Connection, sql: &str, params: impl Params) -> Result<Vec<Row>> {
    let mut stmt = conn.prepare(sql)?;
    let names: Vec<String> = stmt
        .column_names()
        .iter()
        .map(|n| (*n).to_owned())
        .collect();
    let mut rows = stmt.query(params)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let mut map = Row::new();
        for (i, name) in names.iter().enumerate() {
            let value = match row.get_ref(i)? {
                ValueRef::Null | ValueRef::Blob(_) => Value::Null,
                ValueRef::Integer(n) => n.into(),
                ValueRef::Real(n) => n.into(),
                ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned().into(),
            };
            map.insert(name.clone(), value);
        }
        out.push(map);
    }
    Ok(out)
}
