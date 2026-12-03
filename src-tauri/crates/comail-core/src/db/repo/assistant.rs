//! Storage for assistant chats. The turn payload (`data`) and the model
//! messages it added are opaque JSON here; `crate::assistant` owns their shape.

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;

#[derive(Debug, Clone)]
pub struct ChatRow {
    pub id: String,
    pub title: String,
    pub account_id: Option<i64>,
    pub source_ids: Vec<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct TurnRow {
    pub id: String,
    pub seq: i64,
    pub data: String,
    pub messages: String,
}

fn chat_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChatRow> {
    let sources: String = row.get(3)?;
    Ok(ChatRow {
        id: row.get(0)?,
        title: row.get(1)?,
        account_id: row.get(2)?,
        source_ids: serde_json::from_str(&sources).unwrap_or_default(),
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

const CHAT_COLUMNS: &str = "id, title, account_id, source_ids, created_at, updated_at";

pub fn create_chat(
    conn: &Connection,
    id: &str,
    title: &str,
    account_id: Option<i64>,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO assistant_chats (id, title, account_id, source_ids, created_at, updated_at)
         VALUES (?1, ?2, ?3, '[]', ?4, ?4)",
        params![id, title, account_id, now],
    )?;
    Ok(())
}

pub fn get_chat(conn: &Connection, id: &str) -> Result<Option<ChatRow>> {
    Ok(conn
        .query_row(
            &format!("SELECT {CHAT_COLUMNS} FROM assistant_chats WHERE id = ?1"),
            params![id],
            chat_row,
        )
        .optional()?)
}

/// Newest first.
pub fn list_chats(conn: &Connection, limit: i64) -> Result<Vec<ChatRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {CHAT_COLUMNS} FROM assistant_chats ORDER BY updated_at DESC LIMIT ?1"
    ))?;
    let rows = stmt
        .query_map(params![limit], chat_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn rename_chat(conn: &Connection, id: &str, title: &str) -> Result<()> {
    conn.execute(
        "UPDATE assistant_chats SET title = ?2 WHERE id = ?1",
        params![id, title],
    )?;
    Ok(())
}

pub fn delete_chat(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM assistant_turns WHERE chat_id = ?1",
        params![id],
    )?;
    conn.execute("DELETE FROM assistant_chats WHERE id = ?1", params![id])?;
    Ok(())
}

pub fn list_turns(conn: &Connection, chat_id: &str) -> Result<Vec<TurnRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, seq, data, messages FROM assistant_turns WHERE chat_id = ?1 ORDER BY seq",
    )?;
    let rows = stmt
        .query_map(params![chat_id], |row| {
            Ok(TurnRow {
                id: row.get(0)?,
                seq: row.get(1)?,
                data: row.get(2)?,
                messages: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Insert or replace a turn and bump the chat: its sources and `updated_at`.
pub fn save_turn(
    conn: &Connection,
    chat_id: &str,
    turn: &TurnRow,
    source_ids: &[i64],
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO assistant_turns (id, chat_id, seq, data, messages, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(id) DO UPDATE SET data = excluded.data, messages = excluded.messages",
        params![turn.id, chat_id, turn.seq, turn.data, turn.messages, now],
    )?;
    conn.execute(
        "UPDATE assistant_chats SET source_ids = ?2, updated_at = ?3 WHERE id = ?1",
        params![chat_id, serde_json::to_string(source_ids)?, now],
    )?;
    Ok(())
}

pub fn next_seq(conn: &Connection, chat_id: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COALESCE(MAX(seq), 0) + 1 FROM assistant_turns WHERE chat_id = ?1",
        params![chat_id],
        |r| r.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        crate::db::migrations::run(&mut conn).unwrap();
        conn
    }

    #[test]
    fn chat_round_trip_and_cascade() {
        let conn = db();
        create_chat(&conn, "c1", "Quote from IIST", None, 10).unwrap();
        create_chat(&conn, "c2", "Older", Some(1), 5).unwrap();
        assert_eq!(next_seq(&conn, "c1").unwrap(), 1);
        let turn = TurnRow {
            id: "t1".into(),
            seq: 1,
            data: "{\"answer\":\"hi\"}".into(),
            messages: "[]".into(),
        };
        save_turn(&conn, "c1", &turn, &[7, 3], 20).unwrap();
        // Saving again replaces the payload in place.
        let turn = TurnRow {
            data: "{\"answer\":\"done\"}".into(),
            ..turn
        };
        save_turn(&conn, "c1", &turn, &[7, 3, 9], 30).unwrap();
        assert_eq!(next_seq(&conn, "c1").unwrap(), 2);

        let chats = list_chats(&conn, 10).unwrap();
        assert_eq!(chats[0].id, "c1");
        assert_eq!(chats[0].source_ids, vec![7, 3, 9]);
        assert_eq!(chats[0].updated_at, 30);
        let turns = list_turns(&conn, "c1").unwrap();
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].data, "{\"answer\":\"done\"}");

        rename_chat(&conn, "c1", "Renamed").unwrap();
        assert_eq!(get_chat(&conn, "c1").unwrap().unwrap().title, "Renamed");

        delete_chat(&conn, "c1").unwrap();
        assert!(get_chat(&conn, "c1").unwrap().is_none());
        assert!(list_turns(&conn, "c1").unwrap().is_empty());
        assert_eq!(list_chats(&conn, 10).unwrap().len(), 1);
    }
}
