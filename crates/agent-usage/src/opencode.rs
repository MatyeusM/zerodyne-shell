use super::{Tokens, Usage, env_path};

use chrono::{DateTime, Local};
use serde_json::Value;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

pub(super) fn database(data: &Path) -> PathBuf {
    let dir = data.join("opencode");
    if let Some(path) = env_path("OPENCODE_DB") {
        return dir.join(path);
    }
    let db = dir.join("opencode.db");
    let other = dir.join("opencode-v2.db");
    if !db.exists() && other.exists() {
        other
    } else {
        db
    }
}

pub(super) fn collect(
    sqlite: impl Fn(&[&str]) -> Result<String, String>,
    path: &Path,
    usage: &mut Usage,
) {
    if matches!(path.try_exists(), Ok(false)) {
        return;
    }
    usage.status = "unavailable";
    let Some(db) = path.to_str() else { return };
    let query = |sql: &str| sqlite(&["-readonly", "-init", "/dev/null", "-json", db, sql]);
    let Ok(schema) = query(
        "SELECT name FROM sqlite_schema WHERE type='table' AND name IN ('message','session','session_message','session_v2') UNION ALL SELECT 'fork' FROM pragma_table_info('session_v2') WHERE name='fork_session_id'",
    ) else {
        return;
    };
    let Ok(tables) = serde_json::from_str::<Vec<Value>>(&schema) else {
        return;
    };
    let has = |name: &str| tables.iter().any(|v| v["name"] == name);
    // Allow a full day for UTC offsets. Usage applies the exact local boundary.
    let start = usage
        .first
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_millis()
        - 86400000;
    let mut parts = Vec::new();
    if has("session_message") {
        let (join, filter) = if has("session_v2") && has("fork") {
            (
                "LEFT JOIN session_v2 s ON s.id=m.session_id",
                "AND (s.fork_session_id IS NULL OR m.time_created>=s.time_created)",
            )
        } else {
            ("", "")
        };
        parts.push(format!("SELECT m.id,m.session_id,m.time_created AS ts,
            json_extract(m.data,'$.model.providerID') AS provider,
            coalesce(json_extract(m.data,'$.model.id'),json_extract(m.data,'$.model.modelID')) AS model,
            json_extract(m.data,'$.tokens') AS counts
            FROM session_message m {join} WHERE m.time_created >= {start}
            AND m.type IN ('assistant','compaction') AND json_valid(m.data) {filter}"));
    }
    if has("message") {
        let (join, filter) = if has("session") {
            (
                "LEFT JOIN session s ON s.id=m.session_id",
                "AND (s.time_created IS NULL OR coalesce(json_extract(m.data,'$.time.created'),m.time_created)>=s.time_created)",
            )
        } else {
            ("", "")
        };
        parts.push(format!("SELECT m.id,m.session_id,coalesce(json_extract(m.data,'$.time.created'),m.time_created) AS ts,
            json_extract(m.data,'$.providerID') AS provider,json_extract(m.data,'$.modelID') AS model,
            json_extract(m.data,'$.tokens') AS counts FROM message m {join}
            WHERE m.time_created >= {start} AND json_valid(m.data)
            AND json_extract(m.data,'$.role')='assistant' {filter}"));
    }
    if parts.is_empty() {
        return;
    }
    let Ok(raw) = query(&parts.join(" UNION ALL ")) else {
        return;
    };
    if raw.trim().is_empty() {
        usage.status = "ok";
        return;
    }
    let Ok(rows) = serde_json::from_str::<Vec<Value>>(&raw) else {
        return;
    };
    record(rows, usage);
}

fn record(rows: Vec<Value>, usage: &mut Usage) {
    usage.status = "ok";
    let mut seen = HashSet::new();
    for row in rows {
        let Some(at) = row["ts"].as_i64().and_then(DateTime::from_timestamp_millis) else {
            usage.status = "partial";
            continue;
        };
        let Some(c) = row["counts"]
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
        else {
            continue;
        };
        let tokens = Tokens {
            input: c["input"].as_u64().unwrap_or_default(),
            cache_read: c["cache"]["read"].as_u64().unwrap_or_default(),
            cache_write: c["cache"]["write"].as_u64().unwrap_or_default(),
            output: c["output"]
                .as_u64()
                .unwrap_or_default()
                .saturating_add(c["reasoning"].as_u64().unwrap_or_default()),
        };
        if tokens.total() == 0 || !seen.insert(row["id"].to_string()) {
            continue;
        }
        let field = |key: &str| row[key].as_str().unwrap_or("unknown");
        usage.record(
            at.with_timezone(&Local),
            field("session_id"),
            field("provider"),
            field("model"),
            tokens,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sqlite(args: &[&str]) -> Result<String, String> {
        let out = std::process::Command::new("sqlite3")
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
    #[test]
    fn both_schemas_exclude_forks_and_migrated_duplicates() {
        if sqlite(&["--version"]).is_err() {
            return;
        }
        let now = Local::now();
        let ts = now.timestamp_millis();
        let path =
            std::env::temp_dir().join(format!("zerodyne-usage-{}-{ts}.db", std::process::id()));
        std::fs::File::create_new(&path).unwrap();
        let sql = format!(
            r#"CREATE TABLE message(id,session_id,time_created,data);
        CREATE TABLE session_message(id,session_id,time_created,data,type);
        CREATE TABLE session_v2(id,time_created,fork_session_id);
        INSERT INTO session_v2 VALUES('fork',{ts}+1,'s');
        INSERT INTO message VALUES('a','s',{ts},'{{"role":"assistant","tokens":{{"input":7}}}}');
        INSERT INTO message SELECT 'b',session_id,time_created,data FROM message;
        INSERT INTO session_message VALUES('b','s',{ts},'{{"model":{{"providerID":"p","id":"m"}},"tokens":{{"input":1,"output":2,"reasoning":3,"cache":{{"read":4,"write":5}}}}}}','assistant');
        INSERT INTO session_message SELECT 'c','fork',time_created,data,type FROM session_message;"#
        );
        sqlite(&["-init", "/dev/null", path.to_str().unwrap(), &sql]).unwrap();
        let mut u = Usage::new(now.date_naive());
        collect(sqlite, &path, &mut u);
        std::fs::remove_file(path).unwrap();
        assert_eq!(u.status, "ok");
        assert_eq!(u.week.tokens.total(), 22);
        assert_eq!(u.week.models[&("p".into(), "m".into())].output, 5);
    }
}
