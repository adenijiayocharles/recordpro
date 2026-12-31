use super::*;

#[test]
fn nothing_that_can_redirect_a_connection_is_kept_from_the_environment() {
    for name in [
        "PGHOSTADDR",
        "PGHOST",
        "PGSSLROOTCERT",
        "PGPASSFILE",
        "PGOPTIONS",
        "MYSQL_HOST",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "PATH",
        "DYLD_LIBRARY_PATH",
        "SSH_ASKPASS",
        "ALL_PROXY",
    ] {
        assert!(!kept(name), "{name}");
    }
    for name in ["HOME", "USER", "TMPDIR", "SSH_AUTH_SOCK"] {
        assert!(kept(name), "{name}");
    }
}
