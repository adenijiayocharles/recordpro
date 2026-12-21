//! The "Try the sample database" data source: a small shop, built in memory.

use sqlx::sqlite::SqlitePool;

use super::drivers::sqlite;
use crate::error::AppResult;

const STATEMENTS: &[&str] = &[
    "CREATE TABLE customers (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        email VARCHAR(255) NOT NULL,
        country CHAR(2),
        plan TEXT,
        mrr NUMERIC,
        created_at TIMESTAMP
    )",
    "CREATE TABLE products (
        id INTEGER PRIMARY KEY,
        sku TEXT NOT NULL,
        name TEXT NOT NULL,
        price NUMERIC NOT NULL
    )",
    "CREATE TABLE orders (
        id INTEGER PRIMARY KEY,
        customer_id INTEGER NOT NULL REFERENCES customers(id),
        status TEXT NOT NULL,
        created_at TIMESTAMP,
        total NUMERIC
    )",
    "CREATE TABLE order_items (
        id INTEGER PRIMARY KEY,
        order_id INTEGER NOT NULL REFERENCES orders(id),
        product_id INTEGER NOT NULL REFERENCES products(id),
        quantity INTEGER NOT NULL,
        unit_price NUMERIC NOT NULL
    )",
    "CREATE TABLE payments (
        id INTEGER PRIMARY KEY,
        order_id INTEGER NOT NULL REFERENCES orders(id),
        method TEXT NOT NULL,
        amount NUMERIC NOT NULL,
        paid_at TIMESTAMP
    )",
    "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < 2418)
     INSERT INTO customers (id, name, email, country, plan, mrr, created_at)
     SELECT n,
            'Customer ' || n,
            'customer' || n || '@example.com',
            CASE n % 5 WHEN 0 THEN 'GB' WHEN 1 THEN 'US' WHEN 2 THEN 'DE' WHEN 3 THEN 'FR' ELSE 'NG' END,
            CASE n % 4 WHEN 0 THEN 'free' WHEN 1 THEN 'growth' WHEN 2 THEN 'team' ELSE 'enterprise' END,
            round((n * 37 % 5000) + (n % 100) / 100.0, 2),
            date('2021-01-01', '+' || (n % 1200) || ' days')
     FROM seq",
    "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < 40)
     INSERT INTO products (id, sku, name, price)
     SELECT n, 'SKU-' || printf('%04d', n), 'Product ' || n, round(5 + n * 2.5, 2) FROM seq",
    "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < 5000)
     INSERT INTO orders (id, customer_id, status, created_at, total)
     SELECT n,
            (n * 7 % 2418) + 1,
            CASE n % 4 WHEN 0 THEN 'pending' WHEN 1 THEN 'paid' WHEN 2 THEN 'shipped' ELSE 'delivered' END,
            date('2023-01-01', '+' || (n % 700) || ' days'),
            round(20 + (n * 13 % 900), 2)
     FROM seq",
    "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < 12000)
     INSERT INTO order_items (id, order_id, product_id, quantity, unit_price)
     SELECT n, (n % 5000) + 1, (n % 40) + 1, (n % 5) + 1, round(5 + ((n % 40) + 1) * 2.5, 2) FROM seq",
    "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < 5000)
     INSERT INTO payments (id, order_id, method, amount, paid_at)
     SELECT n, n,
            CASE n % 3 WHEN 0 THEN 'card' WHEN 1 THEN 'bank' ELSE 'paypal' END,
            round(20 + (n * 13 % 900), 2),
            date('2023-01-02', '+' || (n % 700) || ' days')
     FROM seq",
];

pub async fn open() -> AppResult<SqlitePool> {
    let pool = sqlite::open_memory().await?;
    for sql in STATEMENTS {
        sqlx::query(*sql).execute(&pool).await?;
    }
    Ok(pool)
}
