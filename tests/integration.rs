use lsmkv::Store;
use tempfile::TempDir;

fn temp_store() -> (Store, TempDir) {
    let dir = TempDir::new().unwrap();
    let store = Store::open(dir.path()).unwrap();
    (store, dir)
}

#[test]
fn test_basic_put_get() {
    let (store, _dir) = temp_store();
    store.put(b"foo", b"bar").unwrap();
    assert_eq!(store.get(b"foo").unwrap(), Some(b"bar".to_vec()));
}

#[test]
fn test_overwrite() {
    let (store, _dir) = temp_store();
    store.put(b"key", b"v1").unwrap();
    store.put(b"key", b"v2").unwrap();
    assert_eq!(store.get(b"key").unwrap(), Some(b"v2".to_vec()));
}

#[test]
fn test_delete() {
    let (store, _dir) = temp_store();
    store.put(b"key", b"val").unwrap();
    store.delete(b"key").unwrap();
    assert_eq!(store.get(b"key").unwrap(), None);
}

#[test]
fn test_missing_key() {
    let (store, _dir) = temp_store();
    assert_eq!(store.get(b"nonexistent").unwrap(), None);
}

#[test]
fn test_flush_and_read() {
    let (store, _dir) = temp_store();
    store.put(b"persisted", b"yes").unwrap();
    store.flush().unwrap();
    assert_eq!(store.get(b"persisted").unwrap(), Some(b"yes".to_vec()));
}

#[test]
fn test_crash_recovery() {
    let dir = TempDir::new().unwrap();
    {
        let store = Store::open(dir.path()).unwrap();
        store.put(b"recover_me", b"value").unwrap();
        // Drop without explicit flush → WAL should survive
    }
    {
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.get(b"recover_me").unwrap(), Some(b"value".to_vec()));
    }
}

#[test]
fn test_many_keys() {
    let (store, _dir) = temp_store();
    for i in 0u32..1000 {
        let key = format!("key-{:06}", i);
        let val = format!("value-{}", i);
        store.put(key.as_bytes(), val.as_bytes()).unwrap();
    }
    for i in 0u32..1000 {
        let key = format!("key-{:06}", i);
        let expected = format!("value-{}", i);
        assert_eq!(
            store.get(key.as_bytes()).unwrap(),
            Some(expected.into_bytes()),
            "mismatch at key {}",
            i
        );
    }
}

#[test]
fn test_binary_keys_and_values() {
    let (store, _dir) = temp_store();
    let key = b"\x00\x01\x02\xff";
    let val = b"\xde\xad\xbe\xef";
    store.put(key, val).unwrap();
    assert_eq!(store.get(key).unwrap(), Some(val.to_vec()));
}

#[test]
fn test_large_value() {
    let (store, _dir) = temp_store();
    let big = vec![0xABu8; 64 * 1024]; // 64 KiB
    store.put(b"big", &big).unwrap();
    assert_eq!(store.get(b"big").unwrap(), Some(big));
}

#[test]
fn test_concurrent_readers() {
    use std::sync::Arc;
    use std::thread;

    let dir = TempDir::new().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    store.put(b"shared", b"data").unwrap();

    let handles: Vec<_> = (0..8).map(|_| {
        let s = Arc::clone(&store);
        thread::spawn(move || {
            assert_eq!(s.get(b"shared").unwrap(), Some(b"data".to_vec()));
        })
    }).collect();

    for h in handles { h.join().unwrap(); }
}
