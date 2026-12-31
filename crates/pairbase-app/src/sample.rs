use std::path::Path;

/// Each sample belongs to the person who created it. Never reset an earlier copy.
pub fn create(dir: &Path) -> Result<String, String> {
    let path = dir.join(format!("sample-{}.sqlite", uuid::Uuid::new_v4()));
    std::fs::File::create_new(&path).map_err(|e| e.to_string())?;
    let seed = || -> rusqlite::Result<()> {
        let db = rusqlite::Connection::open(&path)?;
        db.execute_batch(
            "BEGIN;
             CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, city TEXT);
             CREATE TABLE orders (
                id INTEGER PRIMARY KEY, customer_id INTEGER NOT NULL REFERENCES customers(id),
                status TEXT NOT NULL, total REAL NOT NULL, shipped_at TEXT
             );
             CREATE INDEX orders_customer ON orders(customer_id);
             INSERT INTO customers VALUES
                (1, 'Ada Rivera', 'Lisbon'), (2, 'Sam Park', 'Seoul'), (3, 'Noor Ali', 'Dhaka');
             INSERT INTO orders VALUES
                (4571, 1, 'shipped', 42.50, NULL), (4576, 2, 'shipped', 65, '2026-01-12'),
                (4588, 3, 'shipped', 89, NULL), (4602, 2, 'shipped', 19.95, NULL),
                (4603, 1, 'delivered', 120, '2026-01-14');
             COMMIT;",
        )
    };
    if let Err(error) = seed() {
        let _ = std::fs::remove_file(&path);
        return Err(error.to_string());
    }
    Ok(path.display().to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn samples_are_independent() {
        let dir = tempfile::tempdir().unwrap();
        let first = super::create(dir.path()).unwrap();
        let db = rusqlite::Connection::open(&first).unwrap();
        let count = || {
            db.query_row(
                "SELECT count(*) FROM orders JOIN customers ON customer_id = customers.id
                 WHERE status = 'shipped' AND shipped_at IS NULL",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
        };
        assert_eq!(count(), 3);
        db.execute("UPDATE orders SET status = 'packed' WHERE shipped_at IS NULL", []).unwrap();
        assert_ne!(first, super::create(dir.path()).unwrap());
        assert_eq!(count(), 0);
    }
}
