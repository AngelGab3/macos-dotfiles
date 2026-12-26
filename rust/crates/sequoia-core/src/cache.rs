use crate::config::{cache_dir, ensure_dirs};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize)]
struct CacheEntry<T> {
    ts: f64,
    data: T,
}

pub fn now_unix_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// TTL file cache stored at `~/.cache/sequoia-widgets/{name}.json`
/// in the exact `{ "ts": f64, "data": T }` format shared with the legacy Python scripts.
pub fn cached_call<T, E, F>(name: &str, ttl_seconds: f64, force: bool, f: F) -> Result<T, E>
where
    T: Serialize + DeserializeOwned,
    F: FnOnce() -> Result<T, E>,
{
    ensure_dirs();
    let cache_path = cache_dir().join(format!("{}.json", name));
    let now = now_unix_secs();

    let mut cached_data: Option<T> = None;
    if let Ok(raw) = fs::read_to_string(&cache_path) {
        if let Ok(entry) = serde_json::from_str::<CacheEntry<T>>(&raw) {
            if !force && (now - entry.ts) < ttl_seconds {
                return Ok(entry.data);
            }
            cached_data = Some(entry.data);
        }
    }

    match f() {
        Ok(fresh) => {
            let payload = CacheEntry {
                ts: now,
                data: &fresh,
            };
            if let Ok(encoded) = serde_json::to_string(&payload) {
                let tmp = cache_dir().join(format!(".{}.{}.tmp", name, std::process::id()));
                if fs::write(&tmp, &encoded).is_ok() {
                    if fs::rename(&tmp, &cache_path).is_err() {
                        let _ = fs::remove_file(&tmp);
                        let _ = fs::write(&cache_path, &encoded);
                    }
                } else {
                    let _ = fs::write(&cache_path, &encoded);
                }
            }
            Ok(fresh)
        }
        Err(err) => {
            if let Some(stale) = cached_data {
                Ok(stale)
            } else {
                Err(err)
            }
        }
    }
}
