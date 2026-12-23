//! The user's and the system's base directories, as the XDG base directory
//! specification names them: each variable when it holds an absolute path,
//! its default otherwise, as the specification asks of relative ones. The
//! runtime directory has no default, so without one there is none.

use std::{
    env,
    ffi::OsString,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

const DATA_DIRS: &str = "/usr/local/share:/usr/share";
const CONFIG_DIRS: &str = "/etc/xdg";

/// The home folder: `HOME`, else the user's in the password database, else
/// `/`.
pub fn home() -> PathBuf {
    env::home_dir()
        .filter(|home| home.is_absolute())
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// `XDG_DATA_HOME`, or `~/.local/share`.
pub fn data_home() -> PathBuf {
    base(&process, "XDG_DATA_HOME", &home(), ".local/share")
}

/// `XDG_CONFIG_HOME`, or `~/.config`.
pub fn config_home() -> PathBuf {
    base(&process, "XDG_CONFIG_HOME", &home(), ".config")
}

/// `XDG_CACHE_HOME`, or `~/.cache`.
pub fn cache_home() -> PathBuf {
    base(&process, "XDG_CACHE_HOME", &home(), ".cache")
}

/// `XDG_STATE_HOME`, or `~/.local/state`.
pub fn state_home() -> PathBuf {
    base(&process, "XDG_STATE_HOME", &home(), ".local/state")
}

/// `XDG_RUNTIME_DIR`, where it names an absolute folder.
pub fn runtime_dir() -> Option<PathBuf> {
    runtime_dir_in(&process)
}

fn runtime_dir_in(variable: &impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    absolute(variable("XDG_RUNTIME_DIR"))
}

/// `XDG_DATA_DIRS`, or `/usr/local/share` and `/usr/share`.
pub fn data_dirs() -> Vec<PathBuf> {
    dirs(&process, "XDG_DATA_DIRS", DATA_DIRS)
}

/// `XDG_CONFIG_DIRS`, or `/etc/xdg`.
pub fn config_dirs() -> Vec<PathBuf> {
    dirs(&process, "XDG_CONFIG_DIRS", CONFIG_DIRS)
}

/// The data folders searched, the user's first: [`data_home`], then
/// [`data_dirs`], each once.
pub fn data_folders() -> Vec<PathBuf> {
    folders(&process, &home())
}

/// [`data_folders`] as another process's environment, which `variable`
/// reads, names them; without a `HOME` of its own, its home is `/`.
pub fn data_folders_in(variable: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let home = absolute(variable("HOME")).unwrap_or_else(|| PathBuf::from("/"));
    folders(&variable, &home)
}

fn folders(variable: &impl Fn(&str) -> Option<OsString>, home: &Path) -> Vec<PathBuf> {
    let mut folders = vec![base(variable, "XDG_DATA_HOME", home, ".local/share")];
    for folder in dirs(variable, "XDG_DATA_DIRS", DATA_DIRS) {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

fn base(
    variable: &impl Fn(&str) -> Option<OsString>,
    name: &str,
    home: &Path,
    fallback: &str,
) -> PathBuf {
    absolute(variable(name)).unwrap_or_else(|| home.join(fallback))
}

fn dirs(variable: &impl Fn(&str) -> Option<OsString>, name: &str, fallback: &str) -> Vec<PathBuf> {
    let listed = |list: &[u8]| -> Vec<PathBuf> {
        list.split(|&byte| byte == b':')
            .map(|folder| PathBuf::from(std::ffi::OsStr::from_bytes(folder)))
            .filter(|folder| folder.is_absolute())
            .collect()
    };
    let set = variable(name).map(|list| listed(list.as_bytes()));
    match set {
        Some(set) if !set.is_empty() => set,
        _ => listed(fallback.as_bytes()),
    }
}

fn process(name: &str) -> Option<OsString> {
    env::var_os(name)
}

fn absolute(value: Option<OsString>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|path| path.is_absolute())
}

#[cfg(test)]
mod tests;
