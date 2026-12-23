//! A machine's place in its group, kept in one private file of the Facade home.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use data_encoding::HEXLOWER;
use facade_base::files::private_options;
use iroh::{RelayUrl, SecretKey};
use serde::{Deserialize, Serialize};

use crate::roster::Roster;

/// What a member keeps: its key in this group, the relay the group meets at when that is not
/// one of the public ones, and the roster.
#[derive(Debug, Clone)]
pub struct Membership {
    pub secret: SecretKey,
    pub relay: Option<RelayUrl>,
    pub roster: Roster,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    version: u32,
    secret_key: String,
    relay: Option<RelayUrl>,
    roster: Roster,
}

const VERSION: u32 = 1;

fn file(folder: &Path) -> PathBuf {
    folder.join("group.json")
}

fn invalid(reason: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.into())
}

impl Membership {
    /// Reads the membership kept in `folder`; `None` when this machine is in no group.
    pub fn load(folder: &Path) -> io::Result<Option<Self>> {
        let text = match fs::read_to_string(file(folder)) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let stored: Stored = serde_json::from_str(&text).map_err(|e| invalid(e.to_string()))?;
        if stored.version != VERSION {
            return Err(invalid(format!(
                "group.json has version {}, which this build does not read",
                stored.version
            )));
        }
        let key: [u8; 32] = HEXLOWER
            .decode(stored.secret_key.as_bytes())
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(|| invalid("group.json holds no valid key"))?;
        stored
            .roster
            .verify()
            .map_err(|e| invalid(format!("the saved group: {e}")))?;
        Ok(Some(Self {
            secret: SecretKey::from_bytes(&key),
            relay: stored.relay,
            roster: stored.roster,
        }))
    }

    /// Writes the membership so that a reader sees the old file or the new one, never a part.
    pub fn save(&self, folder: &Path) -> io::Result<()> {
        let stored = Stored {
            version: VERSION,
            secret_key: HEXLOWER.encode(&self.secret.to_bytes()),
            relay: self.relay.clone(),
            roster: self.roster.clone(),
        };
        let text = serde_json::to_string_pretty(&stored).map_err(|e| invalid(e.to_string()))?;
        let part = folder.join("group.json.part");
        let mut writing = private_options()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&part)?;
        writing.write_all(text.as_bytes())?;
        writing.sync_all()?;
        drop(writing);
        fs::rename(&part, file(folder))
    }

    /// Forgets the group: the key goes with it.
    pub fn remove(folder: &Path) -> io::Result<()> {
        match fs::remove_file(file(folder)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn membership() -> Membership {
        let secret = SecretKey::generate();
        let roster =
            Roster::found(&secret, "00000000-0000-4000-8000-000000000001", "a", 1).unwrap();
        Membership {
            secret,
            relay: Some("https://relay.example.org/".parse().unwrap()),
            roster,
        }
    }

    /// GROUP-20: a saved membership reads back the same, and the file is private.
    #[test]
    fn a_membership_reads_back_and_is_private() {
        let folder = crate::testing::Folder::new();
        assert!(Membership::load(folder.path()).unwrap().is_none());
        let saved = membership();
        saved.save(folder.path()).unwrap();
        saved.save(folder.path()).unwrap();
        let read = Membership::load(folder.path()).unwrap().unwrap();
        assert_eq!(read.secret.to_bytes(), saved.secret.to_bytes());
        assert_eq!((read.relay, read.roster), (saved.relay, saved.roster));
        assert!(facade_base::files::is_private(&file(folder.path())).unwrap());
        assert!(!folder.path().join("group.json.part").exists());
    }

    /// GROUP-20: removing the membership leaves no key behind, and removing twice is no error.
    #[test]
    fn a_removed_membership_is_gone() {
        let folder = crate::testing::Folder::new();
        membership().save(folder.path()).unwrap();
        Membership::remove(folder.path()).unwrap();
        Membership::remove(folder.path()).unwrap();
        assert!(Membership::load(folder.path()).unwrap().is_none());
    }

    /// GROUP-21: a file that was changed by hand so that a signature no longer holds is refused
    /// with the reason, not read as an empty group.
    #[test]
    fn a_damaged_file_is_refused() {
        let folder = crate::testing::Folder::new();
        membership().save(folder.path()).unwrap();
        let text = fs::read_to_string(file(folder.path())).unwrap();
        fs::write(
            file(folder.path()),
            text.replace("\"name\": \"a\"", "\"name\": \"b\""),
        )
        .unwrap();
        let error = Membership::load(folder.path()).unwrap_err();
        assert!(error.to_string().contains("signature"), "{error}");
        fs::write(file(folder.path()), "{").unwrap();
        assert!(Membership::load(folder.path()).is_err());
    }
}
