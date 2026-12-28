use super::*;
use crate::connection::config::{ConnectionConfig, Driver};

fn find<'a>(items: &'a [Candidate], name: &str) -> &'a Candidate {
    items
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no {name} in {items:?}"))
}

// ---- JDBC URLs ----

#[test]
fn jdbc_urls_give_driver_host_port_and_database() {
    let t = |url: &str| jdbc(url, None);
    let pg = t("jdbc:postgresql://db.example.com:6543/shop?ssl=true").unwrap();
    assert_eq!(
        (pg.driver, pg.host.as_str(), pg.port, pg.database.as_str()),
        (Driver::Postgres, "db.example.com", 6543, "shop")
    );
    let my = t("jdbc:mysql://10.0.4.12/app").unwrap();
    assert_eq!((my.driver, my.port), (Driver::Mysql, 3306));
    assert_eq!(t("jdbc:mariadb://h:3307/x").unwrap().driver, Driver::Mysql);
    let pg_default = t("jdbc:postgresql://h/").unwrap();
    assert_eq!((pg_default.port, pg_default.database.as_str()), (5432, ""));
    let v6 = t("jdbc:postgresql://[::1]:5433/x").unwrap();
    assert_eq!((v6.host.as_str(), v6.port), ("::1", 5433));
    let first_of_many = t("jdbc:postgresql://a:1,b:2/x").unwrap();
    assert_eq!((first_of_many.host.as_str(), first_of_many.port), ("a", 1));
    assert_eq!(t("jdbc:postgresql:///x").unwrap().host, "localhost");
    let redis = t("jdbc:redis://cache:6380/2").unwrap();
    assert_eq!((redis.driver, redis.port), (Driver::Redis, 6380));
    let mongo = t("mongodb://m:27018/admin").unwrap();
    assert_eq!((mongo.driver, mongo.port), (Driver::Mongodb, 27018));
}

#[test]
fn a_user_and_password_inside_a_url_are_never_kept() {
    let t = jdbc("jdbc:postgresql://u:secret@h:5432/db?password=also", None).unwrap();
    assert_eq!(t.host, "h");
    assert!(!format!("{t:?}").contains("secret") && !format!("{t:?}").contains("also"));
}

#[test]
fn sqlite_urls_give_a_file_with_the_macros_filled_in() {
    let t = |url: &str| jdbc(url, Some("/work/proj")).unwrap();
    assert_eq!(
        t("jdbc:sqlite:/data/dev.db").file.as_deref(),
        Some("/data/dev.db")
    );
    assert_eq!(
        t("jdbc:sqlite:$PROJECT_DIR$/app.db").file.as_deref(),
        Some("/work/proj/app.db")
    );
    assert_eq!(
        t("jdbc:sqlite:relative.db").file.as_deref(),
        Some("/work/proj/relative.db")
    );
    assert_eq!(t("jdbc:sqlite:/data/dev.db").driver, Driver::Sqlite);
}

#[test]
fn urls_for_other_databases_and_nonsense_are_not_understood() {
    for url in [
        "jdbc:oracle:thin:@h:1521:x",
        "jdbc:sqlserver://h",
        "",
        "not a url",
        "jdbc:",
    ] {
        assert!(jdbc(url, None).is_none(), "{url}");
    }
}

// ---- DataGrip ----

const DG_SOURCES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<project version="4">
  <component name="DataSourceManagerImpl" format="xml" multifile-model="true">
    <data-source source="LOCAL" name="prod-postgres" uuid="11111111-1111-1111-1111-111111111111">
      <driver-ref>postgresql</driver-ref>
      <synchronize>true</synchronize>
      <jdbc-driver>org.postgresql.Driver</jdbc-driver>
      <jdbc-url>jdbc:postgresql://analytics.prod.internal:5432/analytics</jdbc-url>
      <working-dir>$ProjectFileDir$</working-dir>
    </data-source>
    <data-source source="LOCAL" name="shop-mysql" uuid="22222222-2222-2222-2222-222222222222">
      <driver-ref>mysql.8</driver-ref>
      <jdbc-driver>com.mysql.cj.jdbc.Driver</jdbc-driver>
      <jdbc-url>jdbc:mysql://10.0.4.12:3306/shop</jdbc-url>
    </data-source>
    <data-source source="LOCAL" name="local-sqlite" uuid="33333333-3333-3333-3333-333333333333">
      <jdbc-url>jdbc:sqlite:$PROJECT_DIR$/dev.db</jdbc-url>
    </data-source>
    <data-source source="LOCAL" name="legacy-oracle" uuid="44444444-4444-4444-4444-444444444444">
      <jdbc-url>jdbc:oracle:thin:@h:1521:x</jdbc-url>
    </data-source>
  </component>
</project>"#;

const DG_LOCAL: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<project version="4">
  <component name="dataSourceStorageLocal" created-in="DB-261.1">
    <data-source name="prod-postgres" uuid="11111111-1111-1111-1111-111111111111">
      <secret-storage>master_key</secret-storage>
      <user-name>analyst</user-name>
    </data-source>
    <data-source name="shop-mysql" uuid="22222222-2222-2222-2222-222222222222">
      <user-name>shop_app</user-name>
    </data-source>
  </component>
</project>"#;

#[test]
fn datagrip_sources_are_read_with_their_users_from_the_local_file() {
    let p = datagrip(DG_SOURCES, Some(DG_LOCAL), Some("/work/proj")).unwrap();
    assert_eq!(p.skipped, 1, "the Oracle source is not supported");
    assert_eq!(p.items.len(), 3);
    let pg = find(&p.items, "prod-postgres");
    assert_eq!(
        (
            pg.driver,
            pg.host.as_str(),
            pg.port,
            pg.database.as_str(),
            pg.user.as_str()
        ),
        (
            Driver::Postgres,
            "analytics.prod.internal",
            5432,
            "analytics",
            "analyst"
        )
    );
    assert_eq!(find(&p.items, "shop-mysql").user, "shop_app");
    let lite = find(&p.items, "local-sqlite");
    assert_eq!(lite.file.as_deref(), Some("/work/proj/dev.db"));
    assert_eq!(lite.user, "");
}

#[test]
fn datagrip_works_without_the_local_file() {
    let p = datagrip(DG_SOURCES, None, None).unwrap();
    assert_eq!(find(&p.items, "prod-postgres").user, "");
}

#[test]
fn datagrip_rejects_text_that_is_not_its_xml() {
    for bad in ["", "not xml", "<project><component></project>", "{\"a\":1}"] {
        assert!(datagrip(bad, None, None).is_err(), "{bad}");
    }
    // Well-formed but with nothing in it is fine: zero sources.
    assert_eq!(datagrip("<project/>", None, None).unwrap().items.len(), 0);
}

#[test]
fn datagrip_refuses_xml_that_tries_to_expand_entities() {
    let bomb = r#"<?xml version="1.0"?><!DOCTYPE p [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;">]><project><x>&b;</x></project>"#;
    // Either rejected or read without expanding anything harmful; it must not hang or grow.
    let _ = datagrip(bomb, None, None);
}

// ---- DBeaver ----

const DBEAVER: &str = r#"{
  "folders": {"Prod": {}},
  "connections": {
    "postgres-jdbc-1": {
      "provider": "postgresql", "driver": "postgres-jdbc", "name": "analytics", "folder": "Prod",
      "configuration": {"host": "db.example.com", "port": "5432", "database": "analytics", "url": "jdbc:postgresql://db.example.com:5432/analytics", "type": "prod", "auth-model": "native"}
    },
    "mysql-1": {
      "provider": "mysql", "driver": "mysql8", "name": "shop",
      "configuration": {"host": "localhost", "port": "3306", "database": "shop", "user": "root"}
    },
    "sqlite-1": {
      "provider": "sqlite", "driver": "sqlite_jdbc", "name": "notes",
      "configuration": {"database": "/Users/me/notes.db"}
    },
    "mongo-1": {
      "provider": "mongodb", "driver": "mongo", "name": "events",
      "configuration": {"host": "m.internal", "port": "27017"}
    },
    "other": {"provider": "oracle", "driver": "oracle_thin", "name": "old", "configuration": {"host": "x"}}
  }
}"#;

#[test]
fn dbeaver_connections_are_read() {
    let p = dbeaver(DBEAVER).unwrap();
    assert_eq!(p.skipped, 1);
    assert_eq!(p.items.len(), 4);
    let pg = find(&p.items, "analytics");
    assert_eq!(
        (
            pg.driver,
            pg.host.as_str(),
            pg.port,
            pg.database.as_str(),
            pg.user.as_str()
        ),
        (Driver::Postgres, "db.example.com", 5432, "analytics", "")
    );
    assert_eq!(find(&p.items, "shop").user, "root");
    assert_eq!(
        find(&p.items, "notes").file.as_deref(),
        Some("/Users/me/notes.db")
    );
    let mongo = find(&p.items, "events");
    assert_eq!((mongo.driver, mongo.port), (Driver::Mongodb, 27017));
}

#[test]
fn dbeaver_rejects_json_that_is_not_its_file() {
    for bad in ["", "[]", "{", "\"x\"", "{\"connections\": 5}"] {
        assert!(dbeaver(bad).is_err(), "{bad}");
    }
    assert_eq!(dbeaver("{}").unwrap().items.len(), 0);
}

// ---- TablePlus ----

const TABLEPLUS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><array>
  <dict>
    <key>ConnectionName</key><string>staging</string>
    <key>Driver</key><string>PostgreSQL</string>
    <key>DatabaseHost</key><string>staging.internal</string>
    <key>DatabasePort</key><string>5432</string>
    <key>DatabaseName</key><string>app</string>
    <key>DatabaseUser</key><string>deploy</string>
  </dict>
  <dict>
    <key>ConnectionName</key><string>cache</string>
    <key>Driver</key><string>Redis</string>
    <key>DatabaseHost</key><string>127.0.0.1</string>
    <key>DatabasePort</key><integer>6379</integer>
  </dict>
  <dict>
    <key>ConnectionName</key><string>notes</string>
    <key>Driver</key><string>SQLite</string>
    <key>DatabasePath</key><string>/Users/me/notes.sqlite</string>
  </dict>
  <dict>
    <key>ConnectionName</key><string>warehouse</string>
    <key>Driver</key><string>Snowflake</string>
  </dict>
</array></plist>"#;

#[test]
fn tableplus_connections_are_read_with_ports_as_text_or_numbers() {
    let p = tableplus(TABLEPLUS.as_bytes()).unwrap();
    assert_eq!(p.skipped, 1);
    let pg = find(&p.items, "staging");
    assert_eq!(
        (
            pg.driver,
            pg.host.as_str(),
            pg.port,
            pg.database.as_str(),
            pg.user.as_str()
        ),
        (Driver::Postgres, "staging.internal", 5432, "app", "deploy")
    );
    assert_eq!(find(&p.items, "cache").port, 6379);
    assert_eq!(
        find(&p.items, "notes").file.as_deref(),
        Some("/Users/me/notes.sqlite")
    );
}

#[test]
fn tableplus_rejects_bytes_that_are_not_a_plist() {
    for bad in [
        &b""[..],
        b"hello",
        b"{\"a\":1}",
        b"<plist><dict></dict></plist>",
    ] {
        assert!(tableplus(bad).is_err(), "{bad:?}");
    }
}

// ---- pgAdmin and Beekeeper ----

#[test]
fn pgadmin_servers_json_is_read() {
    let json = r#"{"Servers": {
        "1": {"Name": "Local", "Group": "Servers", "Host": "localhost", "Port": 5432, "MaintenanceDB": "postgres", "Username": "postgres", "SSLMode": "prefer"},
        "2": {"Name": "By service", "Group": "Servers", "Service": "mydb", "Username": "x"}
    }}"#;
    let p = pgadmin_json(json).unwrap();
    assert_eq!((p.items.len(), p.skipped), (1, 1));
    let s = find(&p.items, "Local");
    assert_eq!(
        (
            s.driver,
            s.host.as_str(),
            s.port,
            s.database.as_str(),
            s.user.as_str()
        ),
        (Driver::Postgres, "localhost", 5432, "postgres", "postgres")
    );
    assert!(pgadmin_json("{}").is_err() && pgadmin_json("nope").is_err());
}

#[test]
fn beekeeper_json_is_read() {
    let json = r#"{"connections": [
        {"name": "pg", "connectionType": "postgresql", "host": "h", "port": 5432, "defaultDatabase": "d", "username": "u"},
        {"name": "my", "connectionType": "mariadb", "host": "m", "port": 3306, "defaultDatabase": "", "username": "root"},
        {"name": "lite", "connectionType": "sqlite", "defaultDatabase": "/tmp/a.db"},
        {"name": "odd", "connectionType": "cassandra", "host": "c"}
    ]}"#;
    let p = beekeeper_json(json).unwrap();
    assert_eq!((p.items.len(), p.skipped), (3, 1));
    assert_eq!(find(&p.items, "my").driver, Driver::Mysql);
    assert_eq!(find(&p.items, "lite").file.as_deref(), Some("/tmp/a.db"));
    assert!(beekeeper_json("[1,2]").is_err());
}

async fn temp_db(sql: &[&str]) -> (tempfile::TempDir, std::path::PathBuf) {
    use sqlx::Connection;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.db");
    let mut c = sqlx::SqliteConnection::connect(&format!("sqlite://{}?mode=rwc", path.display()))
        .await
        .unwrap();
    for s in sql {
        sqlx::query(sqlx::AssertSqlSafe(s.to_string()))
            .execute(&mut c)
            .await
            .unwrap();
    }
    c.close().await.unwrap();
    (dir, path)
}

#[tokio::test]
async fn pgadmin_database_is_read_without_being_changed() {
    let (_d, path) = temp_db(&[
        "CREATE TABLE server (id INTEGER PRIMARY KEY, name TEXT, host TEXT, port INTEGER, maintenance_db TEXT, username TEXT, password TEXT)",
        "INSERT INTO server (name, host, port, maintenance_db, username, password) VALUES ('Local', 'localhost', 5432, 'postgres', 'postgres', 'ENCRYPTED')",
        "INSERT INTO server (name, host, port, maintenance_db, username) VALUES ('No host', NULL, NULL, NULL, NULL)",
    ])
    .await;
    let before = std::fs::read(&path).unwrap();
    let p = pgadmin_db(&path).await.unwrap();
    assert_eq!((p.items.len(), p.skipped), (1, 1));
    assert_eq!(find(&p.items, "Local").user, "postgres");
    assert!(
        !format!("{p:?}").contains("ENCRYPTED"),
        "the password column is never read"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before, "read-only");
}

#[tokio::test]
async fn beekeeper_database_is_read() {
    let (_d, path) = temp_db(&[
        r#"CREATE TABLE saved_connection (id INTEGER PRIMARY KEY, name TEXT, "connectionType" TEXT, host TEXT, port INTEGER, "defaultDatabase" TEXT, username TEXT, password TEXT)"#,
        r#"INSERT INTO saved_connection (name, "connectionType", host, port, "defaultDatabase", username, password) VALUES ('pg', 'postgresql', 'h', 5432, 'd', 'u', 'SECRET')"#,
    ])
    .await;
    let p = beekeeper_db(&path).await.unwrap();
    assert_eq!(find(&p.items, "pg").database, "d");
    assert!(!format!("{p:?}").contains("SECRET"));
}

#[tokio::test]
async fn a_database_without_the_expected_table_is_an_error_not_a_panic() {
    let (_d, path) = temp_db(&["CREATE TABLE other (a INTEGER)"]).await;
    assert!(pgadmin_db(&path).await.is_err());
    assert!(beekeeper_db(&path).await.is_err());
}

// ---- limits and cleaning ----

#[test]
fn text_is_cleaned_and_cut_and_the_list_is_capped() {
    let long = "x".repeat(2000);
    let json = format!(
        r#"{{"connections": {{"a": {{"provider": "postgresql", "name": "bad\u0007name\n{long}", "configuration": {{"host": "{long}", "port": "70000", "database": "d"}}}}}}}}"#
    );
    let p = dbeaver(&json).unwrap();
    let c = &p.items[0];
    assert!(c.name.chars().all(|ch| !ch.is_control()), "{:?}", c.name);
    assert!(c.name.len() <= 120 && c.host.len() <= 255);
    assert_eq!(c.port, 5432, "an impossible port falls back to the default");

    let many: String = (0..600)
        .map(|i| format!(r#""c{i}": {{"provider": "mysql", "name": "n{i}", "configuration": {{"host": "h"}}}}"#))
        .collect::<Vec<_>>()
        .join(",");
    let p = dbeaver(&format!(r#"{{"connections": {{{many}}}}}"#)).unwrap();
    assert_eq!(p.items.len(), MAX_CANDIDATES);
    assert_eq!(p.skipped, 100, "what the cap leaves out is counted");
}

// ---- already added, and becoming a saved source ----

fn saved_pg() -> ConnectionConfig {
    let mut c = ConnectionConfig::sqlite("1".into(), "mine".into(), String::new());
    c.driver = Driver::Postgres;
    c.file = None;
    c.host = "DB.Example.com".into();
    c.port = 5432;
    c.database = "analytics".into();
    c.user = "Analyst".into();
    c
}

fn cand(driver: Driver) -> Candidate {
    Candidate {
        name: "x".into(),
        driver,
        host: "db.example.com".into(),
        port: 5432,
        database: "analytics".into(),
        user: "analyst".into(),
        file: None,
        existing: false,
    }
}

#[test]
fn a_source_already_saved_is_marked_whatever_the_case_of_host_and_user() {
    let mut list = vec![cand(Driver::Postgres)];
    mark_existing(&mut list, &[saved_pg()]);
    assert!(list[0].existing);

    let mut other_db = cand(Driver::Postgres);
    other_db.database = "other".into();
    let mut other_port = cand(Driver::Postgres);
    other_port.port = 6543;
    let mut list = vec![other_db, other_port];
    mark_existing(&mut list, &[saved_pg()]);
    assert!(list.iter().all(|c| !c.existing));
}

#[test]
fn a_saved_sqlite_file_matches_by_path() {
    let saved = ConnectionConfig::sqlite("2".into(), "n".into(), "/a/b.db".into());
    let mut same = cand(Driver::Sqlite);
    same.file = Some("/a/b.db".into());
    let mut diff = cand(Driver::Sqlite);
    diff.file = Some("/a/c.db".into());
    let mut list = vec![same, diff];
    mark_existing(&mut list, &[saved]);
    assert_eq!((list[0].existing, list[1].existing), (true, false));
}

#[test]
fn a_candidate_becomes_a_source_with_no_secret_and_default_settings() {
    let c = cand(Driver::Postgres);
    let cfg = to_config(&c, "new-id".into());
    assert_eq!(cfg.id, "new-id");
    assert_eq!(
        (
            cfg.name.as_str(),
            cfg.driver,
            cfg.host.as_str(),
            cfg.port,
            cfg.database.as_str(),
            cfg.user.as_str()
        ),
        (
            "x",
            Driver::Postgres,
            "db.example.com",
            5432,
            "analytics",
            "analyst"
        )
    );
    assert!(cfg.file.is_none() && !cfg.ssh.enabled);
    assert!(cfg.validate().is_ok());

    let mut lite = cand(Driver::Sqlite);
    lite.file = Some("/a/b.db".into());
    let cfg = to_config(&lite, "i".into());
    assert_eq!(cfg.file.as_deref(), Some("/a/b.db"));
    assert!(cfg.validate().is_ok());
}

#[test]
fn a_source_with_no_user_can_be_saved_but_is_not_valid_until_one_is_entered() {
    let mut c = cand(Driver::Postgres);
    c.user.clear();
    assert!(importable(&to_config(&c, "i".into())).is_ok());
    assert!(to_config(&c, "i".into()).validate().is_err());

    let mut broken = cand(Driver::Postgres);
    broken.host.clear();
    assert!(importable(&to_config(&broken, "i".into())).is_err());
}

// ---- finding the files ----

#[test]
fn files_are_found_in_the_usual_places_and_missing_ones_are_ignored() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let touch = |rel: &str, body: &str| {
        let p = h.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, body).unwrap();
        p
    };
    let proj = h.join("Projects/shop");
    let ds = touch("Projects/shop/.idea/dataSources.xml", "<project/>");
    touch(
        "Library/Application Support/JetBrains/DataGrip2026.3/options/recentProjects.xml",
        &format!(
            r#"<application><component name="RecentProjectsManager"><option name="additionalInfo"><map>
                 <entry key="$USER_HOME$/Projects/shop"/><entry key="{}"/><entry key="$USER_HOME$/Projects/gone"/>
               </map></option></component></application>"#,
            proj.display()
        ),
    );
    let beekeeper = touch("Library/Application Support/beekeeper-studio/app.db", "x");
    let dbeaver = touch(
        "Library/DBeaverData/workspace6/General/.dbeaver/data-sources.json",
        "{}",
    );
    let found = well_known_on(h, false);
    let of = |tool: Tool| -> Vec<&std::path::PathBuf> {
        found
            .iter()
            .filter(|(t, _)| *t == tool)
            .map(|(_, p)| p)
            .collect()
    };
    assert_eq!(
        of(Tool::DataGrip),
        [&ds],
        "the same project listed twice is read once"
    );
    assert_eq!(of(Tool::Beekeeper), [&beekeeper]);
    assert_eq!(of(Tool::DBeaver), [&dbeaver]);
    assert!(of(Tool::TablePlus).is_empty() && of(Tool::PgAdmin).is_empty());
}

#[test]
fn a_file_is_recognised_by_its_name_and_its_start() {
    let t = |name: &str, head: &[u8]| detect(std::path::Path::new(name), head);
    assert_eq!(
        t("/p/.idea/dataSources.xml", b"<?xml"),
        Some(Format::DataGrip)
    );
    assert_eq!(t("/x/data-sources.json", b"{"), Some(Format::DBeaver));
    assert_eq!(t("/x/data-sources-2.json", b"{"), Some(Format::DBeaver));
    assert_eq!(t("/x/Connections.plist", b"<?xml"), Some(Format::TablePlus));
    assert_eq!(t("/x/servers.json", b"{"), Some(Format::PgAdminJson));
    assert_eq!(
        t("/x/pgadmin4.db", b"SQLite format 3\0"),
        Some(Format::PgAdminDb)
    );
    assert_eq!(
        t("/x/app.db", b"SQLite format 3\0"),
        Some(Format::BeekeeperDb)
    );
    assert_eq!(t("/x/connections.json", b"{"), Some(Format::BeekeeperJson));
    assert_eq!(t("/x/notes.txt", b"hello"), None);
    assert_eq!(t("/x/app.db", b"not sqlite"), None);
}

#[test]
fn a_file_over_the_size_limit_is_refused_without_reading_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.json");
    let f = std::fs::File::create(&path).unwrap();
    f.set_len(MAX_FILE + 1).unwrap();
    assert!(read_capped(&path).is_err());
    let small = dir.path().join("small.json");
    std::fs::write(&small, "{}").unwrap();
    assert_eq!(read_capped(&small).unwrap(), b"{}");
    assert!(read_capped(dir.path()).is_err(), "a folder is not a file");
}

#[test]
fn on_windows_the_other_tools_are_looked_for_under_roaming_app_data() {
    let home = tempfile::tempdir().unwrap();
    let roaming = home.path().join("AppData").join("Roaming");
    for file in [
        "DBeaverData/workspace6/General/.dbeaver/data-sources.json",
        "pgadmin/pgadmin4.db",
        "beekeeper-studio/app.db",
        "JetBrains/DataGrip2025.1/options/dataSources.xml",
    ] {
        let path = roaming.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "x").unwrap();
    }
    let mut tools: Vec<String> = well_known_on(home.path(), true)
        .iter()
        .map(|(tool, _)| format!("{tool:?}"))
        .collect();
    tools.sort();
    assert_eq!(tools, ["Beekeeper", "DBeaver", "DataGrip", "PgAdmin"]);
    assert!(well_known_on(home.path(), false).is_empty());
}
