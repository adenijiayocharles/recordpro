use super::*;
use crate::connection::config::Driver;

#[test]
fn statements_per_database() {
    use Isolation::*;
    assert_eq!(
        txn_statements(&Driver::Postgres, TxnAction::Begin, Default),
        ["BEGIN"]
    );
    assert_eq!(
        txn_statements(&Driver::Postgres, TxnAction::Begin, Serializable),
        ["BEGIN ISOLATION LEVEL SERIALIZABLE"]
    );
    assert_eq!(
        txn_statements(&Driver::Mysql, TxnAction::Begin, RepeatableRead),
        [
            "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ",
            "START TRANSACTION"
        ]
    );
    assert_eq!(
        txn_statements(&Driver::Mysql, TxnAction::Begin, Default),
        ["START TRANSACTION"]
    );
    assert_eq!(
        txn_statements(&Driver::Sqlite, TxnAction::Begin, Serializable),
        ["BEGIN"]
    );
    assert_eq!(
        txn_statements(&Driver::Postgres, TxnAction::Commit, ReadCommitted),
        ["COMMIT"]
    );
    assert_eq!(
        txn_statements(&Driver::Mysql, TxnAction::Rollback, Default),
        ["ROLLBACK"]
    );
}
