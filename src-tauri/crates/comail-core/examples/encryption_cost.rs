//! What encryption costs. Run each way in its own process, so memory compares:
//! `cargo run --release -p comail-core --features encryption --example encryption_cost -- <dir> plain|key [messages]`

use comail_core::db::{Db, DbKey, DbOptions};
use rusqlite::params;
use std::time::Instant;

fn rss_mib() -> f64 {
    let pid = std::process::id().to_string();
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .unwrap();
    let kib: f64 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
    kib / 1024.0
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = std::path::Path::new(&args[1]).join(format!("cost-{}.db", args[2]));
    let count: i64 = args.get(3).map_or(50_000, |n| n.parse().unwrap());
    let options = DbOptions {
        page_cache_kib: 4096,
        key: (args[2] == "key").then(|| DbKey::new([5; 32])),
        ..Default::default()
    };
    let start = Instant::now();
    let db = Db::open_with(&path, options).unwrap();
    println!("open       {:>8.1} ms", start.elapsed().as_secs_f64() * 1e3);
    db.write(|c| {
        Ok(c.execute_batch(
            "INSERT INTO accounts (id, email, provider, auth_kind, username,
             imap_host, imap_port, smtp_host, smtp_port, created_at)
             VALUES (1,'me@test.dev','imap','password','me','h',993,'h',587,0);
             INSERT INTO folders (id, account_id, imap_name, role) VALUES (1,1,'INBOX','inbox');",
        )?)
    })
    .await
    .unwrap();

    let start = Instant::now();
    for batch in 0..count / 200 {
        db.write(move |c| {
            let tx = c.transaction()?;
            for i in batch * 200..(batch + 1) * 200 {
                let id = i + 1;
                let body: String = (0..300)
                    .map(|w| format!("word{} ", (id * 7919 + w * 104_729) % 20_011))
                    .collect();
                tx.execute(
                    "INSERT INTO threads (id, account_id, last_message_at) VALUES (?1, 1, ?1)",
                    [id],
                )?;
                tx.execute(
                    "INSERT INTO messages (id, thread_id, account_id, folder_id, uid, subject,
                     from_addr, date) VALUES (?1,?1,1,1,?1,?2,'a@test.dev',?1)",
                    params![id, format!("Subject {id}")],
                )?;
                tx.execute(
                    "INSERT INTO message_bodies (message_id, text_body) VALUES (?1, ?2)",
                    params![id, body],
                )?;
                tx.execute(
                    "INSERT INTO messages_fts (rowid, subject, from_text, to_text, body)
                     VALUES (?1, '', '', '', ?2)",
                    params![id, body],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
        .await
        .unwrap();
    }
    println!(
        "write      {:>8.0} messages/s",
        count as f64 / start.elapsed().as_secs_f64()
    );

    for (name, sql, times) in [
        (
            "list",
            "SELECT COUNT(subject) FROM (SELECT subject FROM messages WHERE folder_id = 1 AND id > ?1 LIMIT 50)",
            500,
        ),
        (
            "open mail",
            "SELECT length(text_body) FROM message_bodies WHERE message_id = ?1",
            2000,
        ),
        (
            "search",
            "SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH 'word' || (?1 % 20011)",
            200,
        ),
    ] {
        let start = Instant::now();
        for i in 0..times {
            let id = (i * 48_271) % count + 1;
            db.read(move |c| {
                Ok(c.prepare_cached(sql)?
                    .query_row([id], |r| r.get::<_, i64>(0))?)
            })
            .await
            .unwrap();
        }
        println!(
            "{name:<10} {:>8.3} ms",
            start.elapsed().as_secs_f64() * 1e3 / times as f64
        );
    }
    println!("memory     {:>8.1} MiB", rss_mib());
    println!(
        "size       {:>8.1} MiB",
        std::fs::metadata(&path).unwrap().len() as f64 / 1048576.0
    );
}
