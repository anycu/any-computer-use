//! Updates: AnyCU runs its own installer (`install.sh`), the one a first install uses, so there is one way in and one
//! set of checks. What the app does around it: docs/behaviour.md, "Updates".

use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Compiled in, never read from the bundle: a changed file in a copy of the app must not run as AnyCU.
const INSTALLER: &str = include_str!("../../../install.sh");

/// Dev builds only (the `update` suite): where the files of a release are, instead of GitHub.
pub fn dev_base() -> Option<String> {
    #[cfg(feature = "dev")]
    if let Ok(base) = std::env::var("ANYCU_RELEASE_BASE")
        && !base.is_empty()
    {
        // `scripts/build-app.sh` looks for these words in a release build, and stops when it finds them.
        eprintln!("anycu: dev release base {base}");
        return Some(base);
    }
    None
}

/// Where the installer leaves the reason when AnyCU had quit before something failed.
fn note() -> PathBuf {
    #[cfg(feature = "dev")]
    if let Some(dir) = std::env::var_os("ANYCU_DIR") {
        return PathBuf::from(dir).join("update-failed");
    }
    anycu_protocol::support_dir().join("update-failed")
}

/// The reason the last update failed, told once.
pub fn failure() -> Option<String> {
    let text = std::fs::read_to_string(note()).ok()?;
    let _ = std::fs::remove_file(note());
    Some(reason(&text))
}

/// Replaces the AnyCU.app in `folder` with `version`. The installer asks this process to quit on the way, so this
/// returns only when it failed before that: with the reason.
pub fn install(version: &str, folder: &str) -> String {
    let mut vars = vec![
        ("ANYCU_UPDATE_PID", std::process::id().to_string()),
        ("ANYCU_UPDATE_NOTE", note().display().to_string()),
        ("ANYCU_VERSION", version.to_string()),
        ("ANYCU_INSTALL_DIR", folder.to_string()),
    ];
    vars.extend(dev_base().map(|base| ("ANYCU_RELEASE_BASE", base)));
    match run(INSTALLER, &vars) {
        Ok(said) => reason(&said),
        Err(e) => format!("The installer could not be started: {e}."),
    }
}

/// Runs a script with a clean environment and gives back what it said on standard error.
fn run(script: &str, vars: &[(&str, String)]) -> std::io::Result<String> {
    // A file and not a pipe: the script goes on after this process has quit, and writing to a pipe nobody reads would
    // kill it halfway. Nobody else can open it: it has no name by the time the script starts.
    let path = std::env::temp_dir().join(format!(
        "anycu-update-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_file(&path);
    let mut said = std::fs::File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)?;
    std::fs::remove_file(&path)?;
    let mut sh = Command::new("/bin/sh")
        .arg("-s")
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("HOME", std::env::home_dir().unwrap_or_default())
        .envs(vars.iter().map(|(k, v)| (k, v)))
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(said.try_clone()?)
        // Not in the app's process group: macOS may end that one together with the app.
        .process_group(0)
        .spawn()?;
    if let Some(mut stdin) = sh.stdin.take() {
        stdin.write_all(script.as_bytes())?;
    }
    sh.wait()?;
    let mut text = String::new();
    said.seek(SeekFrom::Start(0))?;
    said.read_to_string(&mut text)?;
    Ok(text)
}

/// The script's last line, without the name it starts with.
fn reason(text: &str) -> String {
    let last = text.lines().rev().map(str::trim).find(|l| !l.is_empty());
    let last = last.unwrap_or("The installer stopped without a reason.");
    let last = last.strip_prefix("AnyCU: ").unwrap_or(last);
    if last.starts_with("macOS") {
        return last.to_string();
    }
    let (first, rest) = last.split_at(last.chars().next().map_or(0, char::len_utf8));
    first.to_uppercase() + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_gets_only_what_it_is_given() {
        let vars = [("ANYCU_VERSION", "1.0.1".to_string())];
        let said = run("/usr/bin/env >&2", &vars).unwrap();
        let mut names: Vec<_> = said.lines().filter_map(|l| l.split('=').next()).collect();
        names.sort();
        // PWD, SHLVL and _ are the shell's own.
        assert_eq!(
            names,
            ["ANYCU_VERSION", "HOME", "PATH", "PWD", "SHLVL", "_"]
        );
        assert!(said.contains("PATH=/usr/bin:/bin:/usr/sbin:/sbin\n"));
    }

    #[test]
    fn the_last_line_is_the_reason() {
        let said = run("echo first >&2; echo 'AnyCU: no room.' >&2; exit 1", &[]).unwrap();
        assert_eq!(reason(&said), "No room.");
        assert_eq!(reason("AnyCU: macOS said no."), "macOS said no.");
        assert_eq!(reason("\n"), "The installer stopped without a reason.");
    }

    #[test]
    fn the_installer_is_the_one_people_run() {
        assert!(INSTALLER.starts_with("#!/bin/sh\n") && INSTALLER.ends_with("main \"$@\"\n"));
    }

    #[test]
    fn everybody_reads_the_same_note_of_a_start() {
        let app = include_str!("../../../app/Sources/AnyCU/LaunchRules.swift");
        let name = anycu_protocol::STARTED;
        assert!(INSTALLER.contains(&format!("$(getconf DARWIN_USER_TEMP_DIR){name}\"")));
        assert!(app.contains(&format!("\"{name}\"")));
    }

    // The unit tests are built without the dev feature, as a release is.
    #[cfg(not(feature = "dev"))]
    #[test]
    fn a_release_build_ignores_another_release_base() {
        // SAFETY: no other test of this crate reads or writes this variable.
        unsafe { std::env::set_var("ANYCU_RELEASE_BASE", "file:///nowhere") };
        assert_eq!(dev_base(), None);
    }
}
