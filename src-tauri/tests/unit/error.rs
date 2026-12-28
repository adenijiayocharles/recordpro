use super::*;

#[test]
fn an_error_reaches_the_window_with_its_kind_and_message() {
    for (error, code, message) in [
        (AppError::Invalid("no".into()), "invalid", "no"),
        (
            AppError::Tunnel("gone".into()),
            "tunnel",
            "SSH tunnel: gone",
        ),
        (
            AppError::UnknownConnection("x".into()),
            "unknown_connection",
            "unknown connection: x",
        ),
        (
            AppError::Database(sqlx::Error::RowNotFound),
            "database",
            &sqlx::Error::RowNotFound.to_string(),
        ),
    ] {
        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            serde_json::json!({"code": code, "message": message})
        );
    }
}
