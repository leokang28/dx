//! Bounded true-LRU caches, pre-compressed HTTP payloads, and singleflight coalescing.
use axum::{
    body::{Body, Bytes},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::Response,
};
use flate2::{Compression, write::GzEncoder};
use std::{
    collections::HashMap,
    hash::Hash,
    io::Write,
    sync::{
        Arc, Mutex, RwLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

/// Minimum body size in bytes worth gzip-compressing.
pub const GZIP_MIN_BYTES: usize = 1024;

/// Compress bytes with fast pure-Rust gzip (`flate2` + `miniz_oxide`).
/// Returns `None` if below threshold or compressed output is not smaller than input.
pub fn gzip_compress_bytes(data: &[u8]) -> Option<Bytes> {
    if data.len() < GZIP_MIN_BYTES {
        return None;
    }
    let mut enc = GzEncoder::new(Vec::with_capacity(data.len() / 4), Compression::fast());
    enc.write_all(data).ok()?;
    let out = enc.finish().ok()?;
    if out.len() < data.len() {
        Some(Bytes::from(out))
    } else {
        None
    }
}

/// Check whether HTTP `Accept-Encoding` header allows `gzip`.
pub fn accepts_gzip(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|raw| {
            raw.split(',').any(|part| {
                let mut segs = part.trim().split(';');
                let enc = segs.next().unwrap_or("").trim();
                if !enc.eq_ignore_ascii_case("gzip") {
                    return false;
                }
                // Respect explicit `q=0` opt-out.
                for param in segs {
                    let p = param.trim();
                    if let Some(q) = p
                        .strip_prefix("q=")
                        .or_else(|| p.strip_prefix("Q="))
                        .and_then(|v| v.trim().parse::<f32>().ok())
                        && q <= 0.0
                    {
                        return false;
                    }
                }
                true
            })
        })
}

/// Pre-encoded HTTP body caching both raw and gzipped `Bytes` so hot cache hits
/// pay zero serialization and zero compression CPU.
#[derive(Clone, Debug)]
pub struct CachedHttpBody {
    pub plain: Bytes,
    pub gzip: Option<Bytes>,
}

impl CachedHttpBody {
    pub fn from_bytes(plain: Bytes) -> Self {
        let gzip = gzip_compress_bytes(&plain);
        Self { plain, gzip }
    }

    pub async fn from_bytes_async(plain: Bytes) -> Self {
        if plain.len() < 32 * 1024 {
            return Self::from_bytes(plain);
        }
        tokio::task::spawn_blocking(move || Self::from_bytes(plain))
            .await
            .unwrap_or_else(|_| Self {
                plain: Bytes::new(),
                gzip: None,
            })
    }

    pub fn into_response(&self, content_type: &'static str, use_gzip: bool) -> Response {
        let mut resp = if use_gzip && let Some(ref gz) = self.gzip {
            let mut r = Response::new(Body::from(gz.clone()));
            r.headers_mut()
                .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
            r
        } else {
            Response::new(Body::from(self.plain.clone()))
        };
        *resp.status_mut() = StatusCode::OK;
        resp.headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        resp.headers_mut()
            .insert(header::VARY, HeaderValue::from_static("accept-encoding"));
        resp
    }
}

struct LruEntry<V> {
    last_used: AtomicU64,
    inserted_at: Instant,
    value: V,
}

/// Bounded thread-safe true-LRU cache with read-lock hot path and single-entry eviction
/// (eliminates cliff-edge `clear()` thrashing).
pub struct LruCache<K, V> {
    capacity: usize,
    clock: AtomicU64,
    entries: RwLock<HashMap<K, LruEntry<V>>>,
}

impl<K, V> LruCache<K, V>
where
    K: Eq + Hash + Clone,
    V: Clone,
{
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            clock: AtomicU64::new(1),
            entries: RwLock::new(HashMap::with_capacity(cap)),
        }
    }

    fn tick(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::Relaxed)
    }

    pub fn get(&self, key: &K) -> Option<V> {
        let guard = self.entries.read().ok()?;
        let entry = guard.get(key)?;
        entry.last_used.store(self.tick(), Ordering::Relaxed);
        Some(entry.value.clone())
    }

    pub fn get_within(&self, key: &K, ttl: Duration) -> Option<V> {
        let guard = self.entries.read().ok()?;
        let entry = guard.get(key)?;
        if entry.inserted_at.elapsed() > ttl {
            return None;
        }
        entry.last_used.store(self.tick(), Ordering::Relaxed);
        Some(entry.value.clone())
    }

    pub fn insert(&self, key: K, value: V) {
        let Ok(mut guard) = self.entries.write() else {
            return;
        };
        if !guard.contains_key(&key)
            && guard.len() >= self.capacity
            && let Some(coldest_key) = guard
                .iter()
                .min_by_key(|(_, e)| e.last_used.load(Ordering::Relaxed))
                .map(|(k, _)| k.clone())
        {
            guard.remove(&coldest_key);
        }
        let now_tick = self.tick();
        guard.insert(
            key,
            LruEntry {
                last_used: AtomicU64::new(now_tick),
                inserted_at: Instant::now(),
                value,
            },
        );
    }
}

/// Per-key async singleflight lock so concurrent cold cache misses coalesce instead of
/// running duplicate DB/RDS/computation work. Cancel-safe via `OwnedMutexGuard`.
#[derive(Default)]
pub struct SingleFlight {
    locks: Mutex<HashMap<String, Weak<AsyncMutex<()>>>>,
}

impl SingleFlight {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn lock(&self, key: &str) -> OwnedMutexGuard<()> {
        let mtx = {
            let mut guard = self.locks.lock().unwrap_or_else(|e| e.into_inner());
            if guard.len() > 256 {
                guard.retain(|_, w| w.strong_count() > 0);
            }
            if let Some(existing) = guard.get(key).and_then(Weak::upgrade) {
                existing
            } else {
                let fresh = Arc::new(AsyncMutex::new(()));
                guard.insert(key.to_string(), Arc::downgrade(&fresh));
                fresh
            }
        };
        mtx.lock_owned().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_evicts_least_recently_used_not_entire_cache() {
        let cache: LruCache<&str, usize> = LruCache::new(3);
        cache.insert("a", 1);
        cache.insert("b", 2);
        cache.insert("c", 3);
        // Touch "a" so "b" becomes coldest.
        assert_eq!(cache.get(&"a"), Some(1));
        cache.insert("d", 4);
        assert_eq!(cache.get(&"b"), None);
        assert_eq!(cache.get(&"a"), Some(1));
        assert_eq!(cache.get(&"c"), Some(3));
        assert_eq!(cache.get(&"d"), Some(4));
    }

    #[test]
    fn gzip_roundtrip_and_accept_encoding_parser() {
        let mut hdrs = HeaderMap::new();
        assert!(!accepts_gzip(&hdrs));
        hdrs.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("br, gzip"),
        );
        assert!(accepts_gzip(&hdrs));
        hdrs.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("gzip;q=0, deflate"),
        );
        assert!(!accepts_gzip(&hdrs));

        let raw = Bytes::from("{\"hello\":\"world\"}".repeat(200));
        let cached = CachedHttpBody::from_bytes(raw.clone());
        let gz = cached.gzip.as_ref().expect("compressible payload");
        assert!(gz.len() < raw.len() / 5);
    }

    #[tokio::test]
    async fn singleflight_serializes_same_key_and_allows_distinct_keys() {
        let sf = Arc::new(SingleFlight::new());
        let g1 = sf.lock("k1").await;
        // Distinct key acquires immediately.
        let _g2 = tokio::time::timeout(Duration::from_millis(100), sf.lock("k2"))
            .await
            .expect("distinct key must not block");
        let sf2 = sf.clone();
        let waiter = tokio::spawn(async move {
            let _g = sf2.lock("k1").await;
        });
        tokio::time::sleep(Duration::from_millis(15)).await;
        assert!(!waiter.is_finished());
        drop(g1);
        tokio::time::timeout(Duration::from_millis(200), waiter)
            .await
            .expect("waiter should acquire after release")
            .unwrap();
    }
}
