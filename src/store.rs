use crate::*;
use rusqlite::{Connection, OptionalExtension, params};
use std::sync::Mutex;

pub const DAY: i64 = 86400;

pub struct Store(Mutex<Connection>);

// Cancellation handles are meaningful only within this process. Keep the same
// atomic take/list operations without six durable writes per response.
fn table(key: &str) -> &'static str {
    if [
        "web:",
        "trace:",
        "lookup:",
        "repo:",
        "directory:",
        "input:",
        "snippet:",
        "search-cache:",
        "offer:",
        "job:",
        "running:",
        "thread-jobs:",
        "turn-start:",
        "turn-stream:",
        "dm-turn:",
        "vm-job:",
        "vm-stop:",
        "ci-tick:",
    ]
    .iter()
    .any(|p| key.starts_with(p))
    {
        "handles"
    } else {
        "state"
    }
}

impl Store {
    pub fn open(path: &str) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(
            "PRAGMA secure_delete=ON;
            PRAGMA cache_size=-384;
            PRAGMA temp_store=MEMORY;
            CREATE TEMP TABLE handles(key TEXT PRIMARY KEY, value TEXT, expires INTEGER) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS state(key TEXT PRIMARY KEY, value TEXT, expires INTEGER);
            CREATE INDEX IF NOT EXISTS expiry ON state(expires);",
        )?;
        Ok(Self(Mutex::new(db)))
    }

    pub fn prune(&self) -> Result<()> {
        let db = self.0.lock().unwrap();
        db.execute("DELETE FROM state WHERE expires <= ?", [now()])?;
        db.execute("DELETE FROM handles WHERE expires <= ?", [now()])?;
        Ok(())
    }

    pub fn put(&self, key: &str, value: &Value, ttl: i64) -> Result<()> {
        self.0
            .lock()
            .unwrap()
            .prepare_cached(&format!(
                "INSERT OR REPLACE INTO {} VALUES (?, ?, ?)",
                table(key)
            ))?
            .execute(params![key, value.to_string(), now() + ttl])?;
        Ok(())
    }

    pub fn get(&self, key: &str) -> Result<Value> {
        self.read(
            &format!("SELECT value FROM {} WHERE key=? AND expires>?", table(key)),
            key,
        )
    }

    // Atomic consumption protects against retries and simultaneous button clicks.
    pub fn take(&self, key: &str) -> Result<Value> {
        self.read(
            &format!(
                "DELETE FROM {} WHERE key=? AND expires>? RETURNING value",
                table(key)
            ),
            key,
        )
    }

    fn read(&self, sql: &str, key: &str) -> Result<Value> {
        let row: Option<String> = self
            .0
            .lock()
            .unwrap()
            .prepare_cached(sql)?
            .query_row(params![key, now()], |r| r.get(0))
            .optional()?;
        Ok(serde_json::from_str(row.as_deref().unwrap_or("null"))?)
    }

    pub fn list(&self, prefix: &str) -> Result<Vec<Value>> {
        let mut items = Vec::new();
        self.scan(prefix, None, |v| items.push(v))?;
        Ok(items)
    }

    // Process a row at a time while holding the connection. The callback must not
    // re-enter the store. A limit requests the newest keys in descending order.
    pub fn scan(
        &self,
        prefix: &str,
        recent: Option<usize>,
        mut visit: impl FnMut(Value),
    ) -> Result<()> {
        let db = self.0.lock().unwrap();
        let mut stmt = db.prepare_cached(&format!(
            "SELECT value FROM {} WHERE key GLOB ? AND expires>? ORDER BY key {} LIMIT ?",
            table(prefix),
            if recent.is_some() { "DESC" } else { "ASC" }
        ))?;
        let mut rows = stmt.query(params![
            format!("{prefix}*"),
            now(),
            recent.map_or(-1, |n| n as i64)
        ])?;
        while let Some(row) = rows.next()? {
            visit(serde_json::from_str(row.get_ref(0)?.as_str()?)?);
        }
        Ok(())
    }

    pub fn clear(&self, prefix: &str) -> Result<()> {
        self.0.lock().unwrap().execute(
            &format!("DELETE FROM {} WHERE key GLOB ?", table(prefix)),
            [format!("{prefix}*")],
        )?;
        Ok(())
    }

    pub fn live_count(&self, prefix: &str) -> Result<usize> {
        Ok(self.0.lock().unwrap().query_row(
            &format!(
                "SELECT count(*) FROM {} WHERE key GLOB ? AND expires>?",
                table(prefix)
            ),
            params![format!("{prefix}*"), now()],
            |row| row.get(0),
        )?)
    }

    pub fn next_job_due(&self) -> Result<Option<i64>> {
        Ok(self.0.lock().unwrap().query_row(
            "SELECT MIN(json_extract(value,'$.due')) FROM state
             WHERE key GLOB 'work:*' AND expires>? AND json_extract(value,'$.state')='queued'",
            [now()],
            |row| row.get(0),
        )?)
    }

    pub fn next_reminder(&self) -> Result<Option<(String, i64)>> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .query_row(
                "SELECT key, json_extract(value,'$.due') AS due FROM state
             WHERE key GLOB 'reminder:*' AND expires>? ORDER BY due LIMIT 1",
                [now()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    pub fn count(&self, key: &str, ttl: i64) -> Result<i64> {
        Ok(self.0.lock().unwrap().prepare_cached(&format!("INSERT INTO {} VALUES (?,1,?)
            ON CONFLICT(key) DO UPDATE SET value=CASE WHEN expires<=? THEN 1 ELSE value+1 END,
            expires=CASE WHEN expires<=? THEN excluded.expires ELSE expires END RETURNING CAST(value AS INTEGER)",table(key)))?.query_row(
            params![key,now()+ttl,now(),now()], |r| r.get(0))?)
    }
}

impl Store {
    pub fn month(&self) -> Result<String> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .query_row("SELECT strftime('spend:%Y-%m','now')", [], |r| r.get(0))?)
    }
    pub fn charge(&self, key: &str, amount: i64, limit: i64) -> Result<bool> {
        self.charge_all(&[(key, amount, limit)])
    }

    // A denied request must leave both the image quota and monthly balances intact.
    pub fn charge_all(&self, charges: &[(&str, i64, i64)]) -> Result<bool> {
        let mut db = self.0.lock().unwrap();
        let tx = db.transaction()?;
        for &(key, amount, limit) in charges {
            if amount > limit || tx.execute(
                "INSERT INTO state VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=MAX(0,value+?2)
                 WHERE value+?2<=?4", params![key,amount,now()+90*DAY,limit])? != 1 {
                return Ok(false);
            }
        }
        tx.commit()?;
        Ok(true)
    }
}
