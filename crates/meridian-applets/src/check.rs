//! What keeps an applet's folder from working as its manifest says: a
//! manifest the shell cannot read, a program that cannot run, and what the
//! shell leaves out or reads otherwise than written, which it passes over
//! without a word.

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
};

use meridian_desktop::KeyFile;

use crate::{
    program::{MANIFEST, Manifest, ManifestError},
    settings::{Setting, SettingFault},
};

const GROUP: &str = "Applet";

#[derive(Debug, Clone, thiserror::Error)]
pub enum Fault {
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    #[error("{}: there is no such program", .0.display())]
    NoProgram(PathBuf),
    #[error("{}: not a file the shell can run", .0.display())]
    NotAFile(PathBuf),
    #[error("{}: not executable", .0.display())]
    NotExecutable(PathBuf),
    #[error("{}: Places names {place:?}, neither panel nor dock", .path.display())]
    Place { path: PathBuf, place: String },
    #[error("{}: the icon {icon:?} is no picture in the applet's folder", .path.display())]
    Icon { path: PathBuf, icon: String },
    #[error("{}: [Setting {key}]: {fault}", .path.display())]
    Setting {
        path: PathBuf,
        key: String,
        fault: SettingFault,
    },
}

/// What is wrong with the applet in `folder`; none for one that works as
/// its manifest says.
pub fn check(folder: &Path) -> Vec<Fault> {
    let manifest = match Manifest::read(folder) {
        Ok(manifest) => manifest,
        Err(error) => return vec![error.into()],
    };
    let path = folder.join(MANIFEST);
    let keyfile = match KeyFile::load(&path) {
        Ok(keyfile) => keyfile,
        Err(source) => {
            return vec![
                ManifestError::Unreadable {
                    path,
                    source: Arc::new(source),
                }
                .into(),
            ];
        }
    };
    let mut faults: Vec<Fault> = program_faults(&manifest.exec).into_iter().collect();
    if let Some(places) = keyfile.strings(GROUP, "Places") {
        faults.extend(
            (places.into_iter())
                .filter(|place| !["panel", "dock"].contains(&place.as_str()))
                .map(|place| Fault::Place {
                    path: path.clone(),
                    place,
                }),
        );
    }
    if let Some(icon) = keyfile.string(GROUP, "Icon")
        && icon.contains('/')
        && !Path::new(icon.as_str()).is_absolute()
        && manifest.icon != folder.join(icon.as_str()).to_string_lossy()
    {
        faults.push(Fault::Icon {
            path: path.clone(),
            icon,
        });
    }
    for group in keyfile.groups() {
        let key = group.strip_prefix("Setting ").unwrap_or_default().trim();
        faults.extend(
            Setting::faults(&keyfile, group)
                .into_iter()
                .map(|fault| Fault::Setting {
                    path: path.clone(),
                    key: key.to_owned(),
                    fault,
                }),
        );
    }
    faults
}

fn program_faults(exec: &Path) -> Option<Fault> {
    let Ok(metadata) = exec.metadata() else {
        return Some(Fault::NoProgram(exec.to_owned()));
    };
    if !metadata.is_file() {
        Some(Fault::NotAFile(exec.to_owned()))
    } else if metadata.permissions().mode() & 0o111 == 0 {
        Some(Fault::NotExecutable(exec.to_owned()))
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
