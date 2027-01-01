use std::{
    fs,
    io::{self, Read as _},
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
};

use meridian_paired::{
    DeviceKind, PairedStore, clean_name, device_id_for_key, make_private_directory,
};
use snow::{
    Builder,
    params::{DHChoice, NoiseParams},
    resolvers::{CryptoResolver as _, DefaultResolver},
};
use zeroize::Zeroizing;

/// Size in bytes of an X25519 static Noise key.
pub const KEY_BYTES: usize = 32;
const NOISE_KEYGEN_PARAMS: &str = "Noise_XX_25519_AESGCM_SHA256";
const IDENTITY_FILE: &str = "identity";

#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error("{0} is not a valid 32-byte key")]
    InvalidKey(PathBuf),
    #[error("cannot read or write {0}: {1}")]
    Io(PathBuf, io::Error),
    #[error("cryptographic key error: {0}")]
    Crypto(#[from] snow::Error),
}

/// Local static X25519 identity shared with `meridian-stream` in the private
/// trust store directory (`0600` file in a `0700` directory).
#[derive(Clone)]
pub struct Identity {
    private: Zeroizing<Vec<u8>>,
    public: [u8; KEY_BYTES],
    device_id: String,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Identity")
            .field("device_id", &self.device_id)
            .finish_non_exhaustive()
    }
}

impl Identity {
    /// Loads or creates the local identity key inside `store.root()`.
    ///
    /// # Errors
    /// When the directory or key file cannot be read, created, or validated.
    pub fn load(store: &PairedStore) -> Result<Self, IdentityError> {
        Self::load_in(store.root())
    }

    /// Loads or creates the local identity key inside `directory`.
    ///
    /// # Errors
    /// When the directory or key file cannot be read, created, or validated.
    pub fn load_in(directory: &Path) -> Result<Self, IdentityError> {
        make_private_directory(directory)
            .map_err(|error| IdentityError::Io(directory.to_owned(), error))?;
        let path = directory.join(IDENTITY_FILE);
        let private = match read_key_file(&path) {
            Ok(bytes) => bytes,
            Err(IdentityError::Io(_, ref error)) if error.kind() == io::ErrorKind::NotFound => {
                let generated = generate_private_key()?;
                meridian_files::write_whole(
                    &path,
                    &generated,
                    meridian_files::WriteOptions::PRIVATE_SYNCED,
                )
                .map_err(|error| IdentityError::Io(path.clone(), error))?;
                generated
            }
            Err(error) => return Err(error),
        };
        let public = derive_public_key(&private)?;
        let device_id = device_id_for_key(&public);
        Ok(Self {
            private,
            public,
            device_id,
        })
    }

    pub fn private_key(&self) -> &[u8] {
        &self.private
    }

    pub fn public_key(&self) -> [u8; KEY_BYTES] {
        self.public
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }
}

fn read_key_file(path: &Path) -> Result<Zeroizing<Vec<u8>>, IdentityError> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(
            (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK)
                .bits()
                .cast_signed(),
        )
        .open(path)
        .map_err(|error| IdentityError::Io(path.to_owned(), error))?;
    let meta = file
        .metadata()
        .map_err(|error| IdentityError::Io(path.to_owned(), error))?;
    if !meta.is_file() {
        return Err(IdentityError::Io(
            path.to_owned(),
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "identity path is not a regular file",
            ),
        ));
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(KEY_BYTES));
    file.take(KEY_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| IdentityError::Io(path.to_owned(), error))?;
    if bytes.len() != KEY_BYTES {
        return Err(IdentityError::InvalidKey(path.to_owned()));
    }
    Ok(bytes)
}

fn generate_private_key() -> Result<Zeroizing<Vec<u8>>, snow::Error> {
    let params: NoiseParams = NOISE_KEYGEN_PARAMS.parse()?;
    let keypair = Builder::new(params).generate_keypair()?;
    Ok(Zeroizing::new(keypair.private))
}

fn derive_public_key(private: &[u8]) -> Result<[u8; KEY_BYTES], IdentityError> {
    let mut dh = DefaultResolver
        .resolve_dh(&DHChoice::Curve25519)
        .ok_or(snow::Error::Init(snow::error::InitStage::GetDhImpl))?;
    dh.set(private);
    <[u8; KEY_BYTES]>::try_from(dh.pubkey())
        .map_err(|_| IdentityError::InvalidKey(PathBuf::from(IDENTITY_FILE)))
}

/// Resolves the effective display name: configured override if non-empty,
/// otherwise the system host name.
pub fn effective_device_name(configured: &str) -> String {
    let cleaned = clean_name(configured).trim().to_owned();
    if cleaned.is_empty() {
        clean_name(&meridian_desktop::system::host_name())
    } else {
        cleaned
    }
}

/// Best-effort local device class from DMI chassis metadata, defaulting to
/// [`DeviceKind::Desktop`].
pub fn detect_device_kind() -> DeviceKind {
    let Ok(raw) = fs::read_to_string("/sys/class/dmi/id/chassis_type") else {
        return DeviceKind::Desktop;
    };
    match raw.trim().parse::<u16>() {
        Ok(8..=10 | 14 | 31) => DeviceKind::Laptop,
        Ok(30 | 32) => DeviceKind::Tablet,
        Ok(11) => DeviceKind::Phone,
        _ => DeviceKind::Desktop,
    }
}

#[cfg(test)]
mod tests;
