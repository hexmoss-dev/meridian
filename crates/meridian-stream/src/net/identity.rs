//! Who this machine is and who it was paired with, kept as ssh keeps its keys:
//! a file of the user's alone. A key taken from it still needs the account's
//! password to connect.

use std::{io, path::PathBuf};

use meridian_paired::{List, Machine, make_private_directory};
use zeroize::Zeroizing;

use super::secure;

const KEY: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error("{0} is not a key")]
    NotAKey(PathBuf),
    #[error("cannot read or write {0}: {1}")]
    Files(PathBuf, io::Error),
    #[error(transparent)]
    Secure(#[from] snow::Error),
    #[error("neither XDG_DATA_HOME nor HOME says where to keep the keys")]
    NoHome,
}

/// This machine's key, and where its lists are.
pub struct Identity {
    directory: PathBuf,
    pub private: Zeroizing<Vec<u8>>,
}

impl Identity {
    /// The key this machine has, made the first time.
    ///
    /// # Errors
    /// When it cannot be read or written.
    pub fn load() -> Result<Self, IdentityError> {
        let directory = meridian_paired::directory().ok_or(IdentityError::NoHome)?;
        Self::load_in(directory)
    }

    fn load_in(directory: PathBuf) -> Result<Self, IdentityError> {
        make_private_directory(&directory)
            .map_err(|error| IdentityError::Files(directory.clone(), error))?;
        let path = directory.join("identity");
        let private = match meridian_files::read_bounded(&path, KEY as u64) {
            Ok(bytes) => {
                let bytes = Zeroizing::new(bytes);
                if bytes.len() != KEY {
                    return Err(IdentityError::NotAKey(path));
                }
                bytes
            }
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                return Err(IdentityError::NotAKey(path));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let made = secure::new_key()?;
                meridian_files::write_whole(
                    &path,
                    &made,
                    meridian_files::WriteOptions::PRIVATE_SYNCED,
                )
                .map_err(|error| IdentityError::Files(path, error))?;
                made
            }
            Err(error) => return Err(IdentityError::Files(path, error)),
        };
        Ok(Self { directory, private })
    }

    #[cfg(test)]
    pub(crate) fn for_test(directory: PathBuf) -> Result<Self, IdentityError> {
        Self::load_in(directory)
    }

    fn listed(&self, list: List, public: &[u8]) -> PathBuf {
        meridian_paired::file_of(&self.directory, list, &hex::encode(public))
    }

    /// The machine with this key, when it was paired with.
    pub fn machine(&self, list: List, public: &[u8]) -> Option<Machine> {
        Machine::read(self.listed(list, public))
    }

    /// The name of a machine with this key, when it was paired with.
    pub fn name_of(&self, list: List, public: &[u8]) -> Option<String> {
        self.machine(list, public).map(|machine| machine.name)
    }

    /// Remembers a machine as paired with, by its key, the name it gave and
    /// the address it was reached at, if that is known. Paired with again, it
    /// keeps what was chosen for it.
    ///
    /// # Errors
    /// When it cannot be written.
    pub fn remember(
        &self,
        list: List,
        public: &[u8],
        name: &str,
        address: Option<&str>,
    ) -> Result<(), IdentityError> {
        let file = self.listed(list, public);
        let address = address.unwrap_or_default();
        let machine = match Machine::read(file.clone()) {
            Some(mut known) => {
                known.name = meridian_paired::clean_name(name);
                address.clone_into(&mut known.address);
                known
            }
            None => Machine::new(file.clone(), name, address),
        };
        machine
            .keep()
            .map_err(|error| IdentityError::Files(file, error))
    }
}

#[cfg(test)]
mod tests;
