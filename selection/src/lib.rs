// SPDX-License-Identifier: BSD-3-Clause
//! The two providers share this wire identity with clients. Selection is shell
//! policy, separate from the launchers' own layout and appearance preferences.
use std::{
    env,
    fs::{DirBuilder, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

pub const CLASSIC_ID: &str = "ru.medusium.lawn.Launcher.Classic";
pub const FULLSCREEN_ID: &str = "ru.medusium.lawn.Launcher.FullScreen";
pub const INTERFACE: &str = "ru.medusium.lawn.Launcher1";
pub const OBJECT_PATH: &str = "/ru/medusium/lawn/Launcher";
const FILE: &str = "ru.medusium.lawn.LauncherSelection.toml";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Variant {
    #[default]
    Classic,
    FullScreen,
}
impl Variant {
    pub const ALL: [Self; 2] = [Self::Classic, Self::FullScreen];
    pub fn app_id(self) -> &'static str {
        match self {
            Self::Classic => CLASSIC_ID,
            Self::FullScreen => FULLSCREEN_ID,
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Classic => "Lawn Launcher Classic",
            Self::FullScreen => "Lawn Launcher FullScreen",
        }
    }
    pub fn has_categories(self) -> bool {
        self == Self::Classic
    }
    pub fn other(self) -> Self {
        match self {
            Self::Classic => Self::FullScreen,
            Self::FullScreen => Self::Classic,
        }
    }
}

fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}

pub fn path() -> io::Result<PathBuf> {
    let absolute = |var| {
        env::var_os(var)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let root = absolute("XDG_CONFIG_HOME")
        .or_else(|| absolute("HOME").map(|p| p.join(".config")))
        .ok_or_else(|| invalid("No absolute user configuration directory"))?;
    Ok(root.join("medusium").join(FILE))
}

/// Missing file = automatic Classic. Invalid, inaccessible and obsolete files
/// are errors, never an instruction to silently open another provider.
pub fn read() -> io::Result<Option<Variant>> {
    read_at(&path()?)
}

fn read_at(path: &Path) -> io::Result<Option<Variant>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    // SAFETY: geteuid has no arguments and does not access Rust memory.
    if !meta.is_file() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
        return Err(invalid(
            "Launcher selection must be an ordinary user-owned file",
        ));
    }
    let mut input = String::new();
    file.take(4097).read_to_string(&mut input)?;
    if input.len() > 4096 {
        return Err(invalid("Oversized launcher selection"));
    }
    let table: toml::Table =
        toml::from_str(&input).map_err(|_| invalid("Invalid launcher selection TOML"))?;
    if table.len() != 2 || table.get("schema").and_then(|v| v.as_integer()) != Some(1) {
        return Err(invalid("Unknown launcher selection schema"));
    }
    let id = table.get("provider").and_then(|v| v.as_str());
    Variant::ALL
        .into_iter()
        .find(|p| Some(p.app_id()) == id)
        .map(Some)
        .ok_or_else(|| invalid("Unknown launcher provider"))
}

/// Refuse stale or malformed selections instead of overwriting a concurrent edit.
pub fn select(previous: Option<Variant>, next: Variant) -> io::Result<()> {
    let dest = path()?;
    let dir = dest.parent().expect("selection file has a directory");
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)?;
    let meta = directory.metadata()?;
    // SAFETY: geteuid has no arguments.
    if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
        return Err(invalid("Unsafe launcher selection directory"));
    }
    directory.try_lock().map_err(io::Error::from)?;
    if read_at(&dest)? != previous {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "Launcher selection changed; refresh first",
        ));
    }
    let mut tmp = tempfile::Builder::new()
        .prefix(".launcher-selection-")
        .tempfile_in(dir)?;
    writeln!(tmp, "schema = 1\nprovider = \"{}\"", next.app_id())?;
    tmp.as_file().sync_all()?;
    tmp.persist(&dest)?;
    directory.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_supported_names_and_schema_are_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join(FILE);
        assert_eq!(read_at(&p).unwrap(), None);
        for provider in Variant::ALL {
            std::fs::write(&p, format!("schema=1\nprovider={:?}", provider.app_id())).unwrap();
            assert_eq!(read_at(&p).unwrap(), Some(provider));
        }
        for text in [
            "schema=2",
            "schema=1\nprovider=':1.23'",
            "provider='org.cutefish.Launchpad'",
        ] {
            std::fs::write(&p, text).unwrap();
            assert!(read_at(&p).is_err());
        }
    }
}

#[cfg(feature = "bus")]
pub mod bus;
