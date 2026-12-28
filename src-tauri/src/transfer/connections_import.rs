//! Reads the saved connections of other database tools so they can be offered
//! for import. Settings only: no password, key or token is ever read, and the
//! files are untrusted input, so each is size-capped and parsed defensively.
//! DataGrip (`.idea/dataSources.xml`), DBeaver (`data-sources.json`), TablePlus
//! (`Connections.plist`), pgAdmin (`servers.json` or `pgadmin4.db`) and Beekeeper
//! Studio (`app.db` or a JSON export) are understood.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::Row;
use sqlx::sqlite::{SqliteConnectOptions, SqliteRow};

use crate::connection::config::{ConnectionConfig, Driver};
use crate::error::{AppError, AppResult};

/// Largest file that is read into memory.
pub const MAX_FILE: u64 = 8 * 1024 * 1024;
/// Most connections taken from one file; the rest are counted as skipped.
pub const MAX_CANDIDATES: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    DataGrip,
    DBeaver,
    TablePlus,
    PgAdmin,
    Beekeeper,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    DataGrip,
    DBeaver,
    TablePlus,
    PgAdminJson,
    PgAdminDb,
    BeekeeperJson,
    BeekeeperDb,
}

impl Format {
    pub fn tool(self) -> Tool {
        match self {
            Format::DataGrip => Tool::DataGrip,
            Format::DBeaver => Tool::DBeaver,
            Format::TablePlus => Tool::TablePlus,
            Format::PgAdminJson | Format::PgAdminDb => Tool::PgAdmin,
            Format::BeekeeperJson | Format::BeekeeperDb => Tool::Beekeeper,
        }
    }
}

/// One connection found in another tool: settings only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub name: String,
    pub driver: Driver,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub file: Option<String>,
    #[serde(default)]
    pub existing: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct Parsed {
    pub items: Vec<Candidate>,
    /// Entries that were left out: another kind of database, or no address.
    pub skipped: usize,
}

impl Parsed {
    fn push(&mut self, c: Candidate) {
        let ok = !c.name.is_empty()
            && match c.driver {
                Driver::Sqlite => c.file.as_deref().is_some_and(|f| !f.is_empty()),
                _ => !c.host.is_empty(),
            };
        if ok {
            self.items.push(c);
        } else {
            self.skipped += 1;
        }
    }

    fn skip(&mut self) {
        self.skipped += 1;
    }

    fn finish(mut self) -> Parsed {
        if self.items.len() > MAX_CANDIDATES {
            self.skipped += self.items.len() - MAX_CANDIDATES;
            self.items.truncate(MAX_CANDIDATES);
        }
        self
    }
}

fn bad(what: &str) -> AppError {
    AppError::Invalid(format!("This does not look like {what}"))
}

// ---- cleaning ----

fn clean(s: &str, max: usize) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(max)
        .collect()
}

fn default_port(d: Driver) -> u16 {
    match d {
        Driver::Postgres => 5432,
        Driver::Mysql => 3306,
        Driver::Mongodb => 27017,
        Driver::Redis => 6379,
        Driver::Sqlite => 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn cand(
    name: &str,
    driver: Driver,
    host: &str,
    port: Option<i64>,
    database: &str,
    user: &str,
    file: Option<&str>,
) -> Candidate {
    let sqlite = driver == Driver::Sqlite;
    let host = if sqlite {
        String::new()
    } else {
        clean(host, 255)
    };
    let port = match port {
        _ if sqlite => 0,
        Some(p) if (1..=65535).contains(&p) => p as u16,
        _ => default_port(driver),
    };
    let mut name = clean(name, 120);
    if name.is_empty() {
        name = host.clone();
    }
    Candidate {
        name,
        driver,
        host,
        port,
        database: if sqlite {
            String::new()
        } else {
            clean(database, 255)
        },
        user: if sqlite {
            String::new()
        } else {
            clean(user, 255)
        },
        file: if sqlite {
            file.map(|f| clean(f, 4096))
        } else {
            None
        },
        existing: false,
    }
}

fn driver_of(s: &str) -> Option<Driver> {
    let s = s.to_ascii_lowercase();
    if s.contains("postgres") {
        Some(Driver::Postgres)
    } else if s.contains("mysql") || s.contains("mariadb") {
        Some(Driver::Mysql)
    } else if s.contains("sqlite") {
        Some(Driver::Sqlite)
    } else if s.contains("mongo") {
        Some(Driver::Mongodb)
    } else if s.contains("redis") {
        Some(Driver::Redis)
    } else {
        None
    }
}

fn json_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn parse_port(s: &str) -> Option<i64> {
    s.trim().parse().ok()
}

// ---- JDBC and database URLs ----

/// Takes the kind of database, address and database name from a URL. Anything
/// between `//` and `@` (a user name or password) is dropped, and so is the
/// query string, which is where `password=` parameters sit. `project` fills the
/// `$PROJECT_DIR$` macro of SQLite file paths.
pub fn jdbc(url: &str, project: Option<&str>) -> Option<Candidate> {
    let url = url.trim();
    let rest = url.strip_prefix("jdbc:").unwrap_or(url);
    let (scheme, tail) = rest.split_once(':')?;
    let driver = driver_of(scheme)?;
    if driver == Driver::Sqlite {
        let mut path = tail.split(['?', ';']).next().unwrap_or("").to_string();
        let macros = ["$PROJECT_DIR$", "$ProjectFileDir$"];
        if macros.iter().any(|m| path.contains(m)) {
            let dir = project?;
            for m in macros {
                path = path.replace(m, dir);
            }
        } else if !path.starts_with('/') {
            let dir = project?;
            path = format!("{}/{}", dir.trim_end_matches('/'), path);
        }
        if path.is_empty() {
            return None;
        }
        return Some(cand("", driver, "", None, "", "", Some(&path)));
    }
    let tail = tail.strip_prefix("//")?;
    let (authority, path) = tail.split_once('/').unwrap_or((tail, ""));
    let authority = authority.rsplit_once('@').map_or(authority, |(_, a)| a);
    let first = authority.split(',').next().unwrap_or("");
    let (host, port) = if let Some(inner) = first.strip_prefix('[') {
        let (h, after) = inner.split_once(']')?;
        (h, after.strip_prefix(':').and_then(parse_port))
    } else if let Some((h, p)) = first.rsplit_once(':') {
        (h, parse_port(p))
    } else {
        (first, None)
    };
    let host = if host.is_empty() { "localhost" } else { host };
    let database = path.split(['?', ';']).next().unwrap_or("");
    Some(cand("", driver, host, port, database, "", None))
}

// ---- DataGrip ----

pub fn datagrip(main: &str, local: Option<&str>, project: Option<&str>) -> AppResult<Parsed> {
    let doc = roxmltree::Document::parse(main).map_err(|_| bad("a DataGrip data sources file"))?;
    let users: std::collections::HashMap<String, String> = match local {
        Some(text) => roxmltree::Document::parse(text)
            .map(|d| {
                d.descendants()
                    .filter(|n| n.has_tag_name("data-source"))
                    .filter_map(|n| {
                        let user = child_text(n, "user-name")?;
                        Some((n.attribute("uuid")?.to_string(), user))
                    })
                    .collect()
            })
            .unwrap_or_default(),
        None => Default::default(),
    };
    let mut out = Parsed::default();
    for n in doc.descendants().filter(|n| n.has_tag_name("data-source")) {
        let name = n.attribute("name").unwrap_or("");
        let found = child_text(n, "jdbc-url").and_then(|u| jdbc(&u, project));
        let Some(mut c) = found else {
            out.skip();
            continue;
        };
        let user = n
            .attribute("uuid")
            .and_then(|u| users.get(u).cloned())
            .or_else(|| child_text(n, "user-name"))
            .unwrap_or_default();
        c.name = clean(name, 120);
        c.user = if c.driver == Driver::Sqlite {
            String::new()
        } else {
            clean(&user, 255)
        };
        out.push(c);
    }
    Ok(out.finish())
}

fn child_text(n: roxmltree::Node, tag: &str) -> Option<String> {
    n.children()
        .find(|c| c.has_tag_name(tag))
        .and_then(|c| c.text())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

// ---- DBeaver ----

pub fn dbeaver(text: &str) -> AppResult<Parsed> {
    let root: Value = serde_json::from_str(text).map_err(|_| bad("a DBeaver connections file"))?;
    let root = root
        .as_object()
        .ok_or_else(|| bad("a DBeaver connections file"))?;
    let mut out = Parsed::default();
    let Some(conns) = root.get("connections") else {
        return Ok(out);
    };
    let conns = conns
        .as_object()
        .ok_or_else(|| bad("a DBeaver connections file"))?;
    for v in conns.values() {
        let name = json_text(v.get("name"));
        let kind = json_text(v.get("provider"));
        let kind = if kind.is_empty() {
            json_text(v.get("driver"))
        } else {
            kind
        };
        let Some(driver) = driver_of(&kind) else {
            out.skip();
            continue;
        };
        let cfg = v.get("configuration").unwrap_or(&Value::Null);
        let mut host = json_text(cfg.get("host"));
        let mut port = parse_port(&json_text(cfg.get("port")));
        let mut database = json_text(cfg.get("database"));
        if driver == Driver::Sqlite {
            out.push(cand(&name, driver, "", None, "", "", Some(&database)));
            continue;
        }
        if let (true, Some(u)) = (host.is_empty(), jdbc(&json_text(cfg.get("url")), None)) {
            host = u.host;
            port = port.or(Some(u.port as i64));
            if database.is_empty() {
                database = u.database;
            }
        }
        let user = json_text(cfg.get("user"));
        out.push(cand(&name, driver, &host, port, &database, &user, None));
    }
    Ok(out.finish())
}

// ---- TablePlus ----

pub fn tableplus(bytes: &[u8]) -> AppResult<Parsed> {
    let value = plist::Value::from_reader(std::io::Cursor::new(bytes))
        .map_err(|_| bad("a TablePlus connections file"))?;
    let list = value
        .as_array()
        .ok_or_else(|| bad("a TablePlus connections file"))?;
    let text = |d: &plist::Dictionary, k: &str| -> String {
        match d.get(k) {
            Some(plist::Value::String(s)) => s.clone(),
            Some(v) => v
                .as_signed_integer()
                .map(|i| i.to_string())
                .unwrap_or_default(),
            None => String::new(),
        }
    };
    let mut out = Parsed::default();
    for entry in list {
        let Some(d) = entry.as_dictionary() else {
            out.skip();
            continue;
        };
        let Some(driver) = driver_of(&text(d, "Driver")) else {
            out.skip();
            continue;
        };
        let name = text(d, "ConnectionName");
        if driver == Driver::Sqlite {
            out.push(cand(
                &name,
                driver,
                "",
                None,
                "",
                "",
                Some(&text(d, "DatabasePath")),
            ));
        } else {
            out.push(cand(
                &name,
                driver,
                &text(d, "DatabaseHost"),
                parse_port(&text(d, "DatabasePort")),
                &text(d, "DatabaseName"),
                &text(d, "DatabaseUser"),
                None,
            ));
        }
    }
    Ok(out.finish())
}

// ---- pgAdmin and Beekeeper Studio ----

pub fn pgadmin_json(text: &str) -> AppResult<Parsed> {
    let root: Value = serde_json::from_str(text).map_err(|_| bad("a pgAdmin servers file"))?;
    let servers = root
        .get("Servers")
        .and_then(Value::as_object)
        .ok_or_else(|| bad("a pgAdmin servers file"))?;
    let mut out = Parsed::default();
    for s in servers.values() {
        out.push(cand(
            &json_text(s.get("Name")),
            Driver::Postgres,
            &json_text(s.get("Host")),
            parse_port(&json_text(s.get("Port"))),
            &json_text(s.get("MaintenanceDB")),
            &json_text(s.get("Username")),
            None,
        ));
    }
    Ok(out.finish())
}

pub fn beekeeper_json(text: &str) -> AppResult<Parsed> {
    let root: Value = serde_json::from_str(text).map_err(|_| bad("a Beekeeper Studio export"))?;
    let list = root
        .get("connections")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("a Beekeeper Studio export"))?;
    let mut out = Parsed::default();
    for c in list {
        let Some(driver) = driver_of(&json_text(c.get("connectionType"))) else {
            out.skip();
            continue;
        };
        let name = json_text(c.get("name"));
        let db = json_text(c.get("defaultDatabase"));
        if driver == Driver::Sqlite {
            out.push(cand(&name, driver, "", None, "", "", Some(&db)));
        } else {
            out.push(cand(
                &name,
                driver,
                &json_text(c.get("host")),
                parse_port(&json_text(c.get("port"))),
                &db,
                &json_text(c.get("username")),
                None,
            ));
        }
    }
    Ok(out.finish())
}

/// Opens another tool's SQLite file read-only. Only the columns named in `sql`
/// are read, so a password column next to them is never touched.
async fn rows(path: &Path, sql: &'static str, what: &str) -> AppResult<Vec<SqliteRow>> {
    use sqlx::Connection;
    let opts = SqliteConnectOptions::new().filename(path).read_only(true);
    let mut conn = sqlx::SqliteConnection::connect_with(&opts)
        .await
        .map_err(|_| bad(what))?;
    let rows = sqlx::query(sql)
        .fetch_all(&mut conn)
        .await
        .map_err(|_| bad(what));
    let _ = conn.close().await;
    rows
}

fn opt_text(r: &SqliteRow, i: usize) -> String {
    r.try_get::<Option<String>, _>(i)
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn opt_int(r: &SqliteRow, i: usize) -> Option<i64> {
    r.try_get::<Option<i64>, _>(i).ok().flatten()
}

pub async fn pgadmin_db(path: &Path) -> AppResult<Parsed> {
    let list = rows(
        path,
        "SELECT name, host, port, maintenance_db, username FROM server",
        "a pgAdmin database",
    )
    .await?;
    let mut out = Parsed::default();
    for r in &list {
        out.push(cand(
            &opt_text(r, 0),
            Driver::Postgres,
            &opt_text(r, 1),
            opt_int(r, 2),
            &opt_text(r, 3),
            &opt_text(r, 4),
            None,
        ));
    }
    Ok(out.finish())
}

pub async fn beekeeper_db(path: &Path) -> AppResult<Parsed> {
    let list = rows(
        path,
        r#"SELECT name, "connectionType", host, port, "defaultDatabase", username FROM saved_connection"#,
        "a Beekeeper Studio database",
    )
    .await?;
    let mut out = Parsed::default();
    for r in &list {
        let Some(driver) = driver_of(&opt_text(r, 1)) else {
            out.skip();
            continue;
        };
        let name = opt_text(r, 0);
        let db = opt_text(r, 4);
        if driver == Driver::Sqlite {
            out.push(cand(&name, driver, "", None, "", "", Some(&db)));
        } else {
            out.push(cand(
                &name,
                driver,
                &opt_text(r, 2),
                opt_int(r, 3),
                &db,
                &opt_text(r, 5),
                None,
            ));
        }
    }
    Ok(out.finish())
}

// ---- files ----

/// Reads a whole file, refusing anything that is not a plain file or is larger
/// than `MAX_FILE`. The read itself is capped too, in case the file grows.
pub fn read_capped(path: &Path) -> AppResult<Vec<u8>> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(AppError::Invalid("That is not a file".into()));
    }
    if meta.len() > MAX_FILE {
        return Err(AppError::Invalid(
            "That file is too large to be a connections file".into(),
        ));
    }
    let mut buf = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_FILE {
        return Err(AppError::Invalid(
            "That file is too large to be a connections file".into(),
        ));
    }
    Ok(buf)
}

fn read_text(path: &Path) -> AppResult<String> {
    String::from_utf8(read_capped(path)?)
        .map_err(|_| AppError::Invalid("That file is not text".into()))
}

fn read_head(path: &Path) -> Vec<u8> {
    let mut head = Vec::new();
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(16).read_to_end(&mut head);
    }
    head
}

/// Which tool wrote a file, from its name and its first bytes.
pub fn detect(path: &Path, head: &[u8]) -> Option<Format> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    let sqlite = head.starts_with(b"SQLite format 3\0");
    match name.as_str() {
        "datasources.xml" => Some(Format::DataGrip),
        "connections.plist" => Some(Format::TablePlus),
        "servers.json" => Some(Format::PgAdminJson),
        "connections.json" => Some(Format::BeekeeperJson),
        "pgadmin4.db" if sqlite => Some(Format::PgAdminDb),
        "app.db" if sqlite => Some(Format::BeekeeperDb),
        n if n.starts_with("data-sources") && n.ends_with(".json") => Some(Format::DBeaver),
        _ => None,
    }
}

/// Reads one file, whichever tool it came from.
pub async fn load(path: &Path) -> AppResult<(Tool, Parsed)> {
    let head = read_head(path);
    let Some(format) = detect(path, &head) else {
        return Err(AppError::Invalid(
            "RecordPro does not recognise this file. Choose a DataGrip dataSources.xml, a DBeaver data-sources.json, a TablePlus Connections.plist, a pgAdmin servers.json or database, or a Beekeeper Studio database.".into(),
        ));
    };
    let parsed = match format {
        Format::DataGrip => {
            let local = path.with_file_name("dataSources.local.xml");
            let local = local.is_file().then(|| read_text(&local).ok()).flatten();
            let project = path
                .parent()
                .filter(|p| p.file_name().is_some_and(|n| n == ".idea"))
                .and_then(Path::parent)
                .map(|p| p.to_string_lossy().into_owned());
            datagrip(&read_text(path)?, local.as_deref(), project.as_deref())?
        }
        Format::DBeaver => dbeaver(&read_text(path)?)?,
        Format::TablePlus => tableplus(&read_capped(path)?)?,
        Format::PgAdminJson => pgadmin_json(&read_text(path)?)?,
        Format::BeekeeperJson => beekeeper_json(&read_text(path)?)?,
        Format::PgAdminDb => pgadmin_db(path).await?,
        Format::BeekeeperDb => beekeeper_db(path).await?,
    };
    Ok((format.tool(), parsed))
}

/// The files other tools keep their connections in, when they exist.
pub fn well_known(home: &Path) -> Vec<(Tool, PathBuf)> {
    well_known_on(home, cfg!(windows))
}

/// TablePlus keeps another format on Windows, so it is only looked for on a Mac.
fn well_known_on(home: &Path, windows: bool) -> Vec<(Tool, PathBuf)> {
    let support = if windows {
        home.join("AppData").join("Roaming")
    } else {
        home.join("Library/Application Support")
    };
    let dbeaver = if windows {
        support.join("DBeaverData")
    } else {
        home.join("Library/DBeaverData")
    };
    let mut found: Vec<(Tool, PathBuf)> = Vec::new();
    let mut add = |tool: Tool, p: PathBuf| {
        if p.is_file() && !found.iter().any(|(_, q)| *q == p) {
            found.push((tool, p));
        }
    };

    // DataGrip keeps data sources per project; its recent projects name them.
    if let Ok(dirs) = std::fs::read_dir(support.join("JetBrains")) {
        let mut dirs: Vec<PathBuf> = dirs.flatten().map(|d| d.path()).collect();
        dirs.sort();
        for dir in dirs {
            let is_datagrip = dir.file_name().is_some_and(|n| {
                n.to_string_lossy()
                    .to_ascii_lowercase()
                    .starts_with("datagrip")
            });
            if !is_datagrip {
                continue;
            }
            add(Tool::DataGrip, dir.join("options/dataSources.xml"));
            let recent = dir.join("options/recentProjects.xml");
            let Ok(text) = read_text(&recent) else {
                continue;
            };
            let Ok(doc) = roxmltree::Document::parse(&text) else {
                continue;
            };
            let home_text = home.to_string_lossy();
            for key in doc
                .descendants()
                .filter(|n| n.has_tag_name("entry"))
                .filter_map(|n| n.attribute("key"))
            {
                let project = PathBuf::from(key.replace("$USER_HOME$", &home_text));
                if project.is_absolute() {
                    add(
                        Tool::DataGrip,
                        project.join(".idea").join("dataSources.xml"),
                    );
                }
            }
        }
    }

    if let Ok(spaces) = std::fs::read_dir(dbeaver.join("workspace6")) {
        let mut spaces: Vec<PathBuf> = spaces.flatten().map(|d| d.path()).collect();
        spaces.sort();
        for space in spaces {
            if let Ok(files) = std::fs::read_dir(space.join(".dbeaver")) {
                let mut files: Vec<PathBuf> = files.flatten().map(|f| f.path()).collect();
                files.sort();
                for f in files {
                    if detect(&f, &[]) == Some(Format::DBeaver) {
                        add(Tool::DBeaver, f);
                    }
                }
            }
        }
    }

    if !windows {
        add(
            Tool::TablePlus,
            support.join("com.tinyapp.TablePlus/Data/Connections.plist"),
        );
    }
    add(Tool::PgAdmin, support.join("pgadmin/pgadmin4.db"));
    add(Tool::PgAdmin, home.join(".pgadmin/pgadmin4.db"));
    add(Tool::Beekeeper, support.join("beekeeper-studio/app.db"));
    found
}

// ---- becoming saved sources ----

/// Marks the candidates that match a source already saved: the same file for
/// SQLite, otherwise the same kind, host, port and database, and the same user
/// when the candidate names one (host and user compared without case).
pub fn mark_existing(items: &mut [Candidate], saved: &[ConnectionConfig]) {
    for c in items {
        c.existing = saved.iter().any(|s| {
            s.driver == c.driver
                && match c.driver {
                    Driver::Sqlite => s.file == c.file,
                    _ => {
                        s.host.eq_ignore_ascii_case(&c.host)
                            && s.port == c.port
                            && s.database == c.database
                            && (c.user.is_empty() || s.user.eq_ignore_ascii_case(&c.user))
                    }
                }
        });
    }
}

/// A saved source with default settings and no secrets.
pub fn to_config(c: &Candidate, id: String) -> ConnectionConfig {
    let mut cfg = ConnectionConfig::sqlite(id, c.name.clone(), String::new());
    cfg.driver = c.driver;
    if c.driver == Driver::Sqlite {
        cfg.file = c.file.clone();
    } else {
        cfg.file = None;
        cfg.host = c.host.clone();
        cfg.port = c.port;
        cfg.database = c.database.clone();
        cfg.user = c.user.clone();
    }
    cfg
}

/// Whether a source may be saved. A missing user is allowed, because the file
/// may not have said and the user can be entered when connecting.
pub fn importable(cfg: &ConnectionConfig) -> Result<(), String> {
    let mut check = cfg.clone();
    if check.user.trim().is_empty() && matches!(check.driver, Driver::Postgres | Driver::Mysql) {
        check.user = "user".into();
    }
    check.validate()
}

#[cfg(test)]
#[path = "../../tests/unit/transfer/connections_import.rs"]
mod tests;
