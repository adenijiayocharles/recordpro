//! What differs between the systems the app runs on.

use std::path::PathBuf;
use std::process::Command;

/// Where saved passwords are kept, for messages.
pub const SECRET_STORE: &str = if cfg!(windows) {
    "Windows Credential Manager"
} else {
    "Keychain"
};

/// `HOME`, or the user profile on Windows.
pub fn home_dir() -> Option<PathBuf> {
    std::env::home_dir().filter(|home| !home.as_os_str().is_empty())
}

/// `~/x` (or `~\x` on Windows) to the home folder, and `~` alone to the folder itself.
pub fn expand_home(path: &str) -> PathBuf {
    let rest = if path == "~" {
        Some("")
    } else {
        path.strip_prefix('~')
            .and_then(|rest| rest.strip_prefix(std::path::is_separator))
    };
    match (rest, home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

/// Windows opens a console window for a console program started by an app with
/// none of its own, such as `ssh` or `pg_dump`. This stops it.
pub fn no_window(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// The command that ends a process for good.
pub fn kill(pid: u32) -> Command {
    let pid = pid.to_string();
    #[cfg(windows)]
    let (program, args) = ("taskkill", ["/F", "/T", "/PID", &pid]);
    #[cfg(not(windows))]
    let (program, args) = ("kill", ["-KILL", &pid]);
    let mut command = Command::new(program);
    command.args(args);
    no_window(&mut command);
    command
}

/// A program that runs for half a minute, for tests that need one to stop.
#[cfg(test)]
pub fn sleeper() -> Command {
    #[cfg(windows)]
    let (program, args) = ("ping", vec!["-n", "30", "127.0.0.1"]);
    #[cfg(not(windows))]
    let (program, args) = ("sleep", vec!["30"]);
    let mut command = Command::new(program);
    command.args(args).stdout(std::process::Stdio::null());
    command
}

/// A program that exits at once.
#[cfg(test)]
pub fn quick() -> Command {
    #[cfg(windows)]
    let (program, args) = ("cmd", vec!["/C", "exit 0"]);
    #[cfg(not(windows))]
    let (program, args) = ("true", Vec::<&str>::new());
    let mut command = Command::new(program);
    command.args(args);
    command
}
