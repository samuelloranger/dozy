//! Web Push subscriptions: one row per browser/device, keyed by push endpoint.

use super::Store;
use super::model::PushSubscription;
use anyhow::Result;
use rusqlite::params;

impl Store {
    pub fn push_subscriptions(&self) -> Result<Vec<PushSubscription>> {
        let db = self.db();
        let mut statement = db.prepare("SELECT endpoint, p256dh, auth FROM push_subscriptions ORDER BY created_at")?;
        let rows = statement.query_map([], |r| {
            Ok(PushSubscription { endpoint: r.get(0)?, p256dh: r.get(1)?, auth: r.get(2)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn push_subscription_count(&self) -> Result<usize> {
        let n: i64 = self.db().query_row("SELECT count(*) FROM push_subscriptions", [], |r| r.get(0))?;
        Ok(n as usize)
    }

    /// A browser can rotate keys for the same endpoint; the newest keys replace the old ones.
    pub fn save_push_subscription(&self, subscription: &PushSubscription, now: i64) -> Result<()> {
        self.db().execute(
            "INSERT INTO push_subscriptions (endpoint, p256dh, auth, created_at, updated_at) VALUES (?1,?2,?3,?4,?4)
             ON CONFLICT(endpoint) DO UPDATE SET p256dh=?2, auth=?3, updated_at=?4",
            params![subscription.endpoint, subscription.p256dh, subscription.auth, now],
        )?;
        Ok(())
    }

    pub fn delete_push_subscription(&self, endpoint: &str) -> Result<bool> {
        Ok(self.db().execute("DELETE FROM push_subscriptions WHERE endpoint=?1", [endpoint])? > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subscription_round_trips_and_rotates_its_keys() {
        let path = std::env::temp_dir().join(format!("dozy-push-store-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let store = Store::open(&path).unwrap();
        let first = PushSubscription {
            endpoint: "https://push.example/one".into(),
            p256dh: "old-key".into(),
            auth: "old-auth".into(),
        };
        store.save_push_subscription(&first, 10).unwrap();
        store.save_push_subscription(&first, 10).unwrap();
        assert_eq!(store.push_subscription_count().unwrap(), 1);
        let rotated = PushSubscription { p256dh: "new-key".into(), auth: "new-auth".into(), ..first.clone() };
        store.save_push_subscription(&rotated, 20).unwrap();
        let all = store.push_subscriptions().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].p256dh.as_str(), all[0].auth.as_str()), ("new-key", "new-auth"));
        assert!(store.delete_push_subscription(&first.endpoint).unwrap());
        assert_eq!(store.push_subscription_count().unwrap(), 0);
        drop(store);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }
}
