// SPDX-License-Identifier: MIT
//! Adapted from Lawn Dock's authoritative Toolkit registry adapter; never parses desktop Exec ourselves.
use crate::{Variant, model::App};
use async_channel::{Receiver, Sender};
use lawn_toolkit::base::{
    application_bundle, application_registry::ApplicationRegistry, desktop_entry::DesktopEntry,
    event_loop::EventLoop, locale::Locale, timer::Timer,
};
use std::{
    collections::BTreeMap,
    env, io,
    path::{Path, PathBuf},
    process::{Child, Command},
    rc::Rc,
    time::Duration,
};

#[derive(Clone, Default)]
pub struct Catalog {
    entries: BTreeMap<String, DesktopEntry>,
}
fn absolute_env(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}
fn desktop_paths() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = absolute_env("XDG_DATA_HOME")
        .or_else(|| absolute_env("HOME").map(|p| p.join(".local/share")))
    {
        roots.push(home.join("applications"));
        if env::var_os("XDG_DATA_DIRS").is_none_or(|v| v.is_empty()) {
            roots.push(home.join("flatpak/exports/share/applications"));
        }
    }
    if let Some(dirs) = env::var_os("XDG_DATA_DIRS").filter(|v| !v.is_empty()) {
        roots.extend(
            env::split_paths(&dirs)
                .filter(|p| p.is_absolute())
                .map(|p| p.join("applications")),
        );
    } else {
        roots.extend(
            [
                "/var/lib/flatpak/exports/share/applications",
                "/usr/local/share/applications",
                "/usr/share/applications",
                "/var/lib/snapd/desktop/applications",
            ]
            .map(PathBuf::from),
        );
    }
    roots
}
fn registry(ev: &Rc<EventLoop>) -> Rc<ApplicationRegistry> {
    ApplicationRegistry::create(
        ev,
        desktop_paths(),
        application_bundle::applications_directories(),
    )
}
fn desktops() -> Vec<String> {
    env::var("XDG_CURRENT_DESKTOP")
        .ok()
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.split(':')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_else(|| vec!["Lawn".into()])
}
impl Catalog {
    pub fn from_registry(registry: &ApplicationRegistry) -> Self {
        let desks = desktops();
        let entries = registry
            .entries()
            .into_iter()
            .filter(|d| d.should_show_in(&desks) && !d.terminal && d.entry_type == "Application")
            .filter(|d| {
                ![Variant::Classic.app_id(), Variant::FullScreen.app_id()].contains(&d.id.as_str())
            })
            .filter(|d| {
                !d.id.is_empty()
                    && !d.id.chars().any(char::is_control)
                    && d.id.len() <= 4096
                    && Path::new(&d.path).is_absolute()
            })
            .map(|d| (d.id.clone(), (*d).clone()))
            .collect();
        Self { entries }
    }
    // TODO: Preserve Toolkit registry order for newly discovered applications.
    pub fn model_apps(&self) -> Vec<App> {
        self.entries
            .values()
            .map(|d| App {
                id: d.id.clone(),
                name: d.name.clone(),
                generic_name: d.generic_name.clone(),
                comment: d.comment.clone(),
                icon: d.icon.clone(),
                categories: d.categories.clone(),
            })
            .collect()
    }
    pub fn get(&self, id: &str) -> Option<&DesktopEntry> {
        self.entries.get(id)
    }
    pub fn discover() -> io::Result<Self> {
        let ev = EventLoop::new()?;
        let reg = registry(&ev);
        let weak = Rc::downgrade(&ev);
        let r = Rc::downgrade(&reg);
        let _sub = reg.changed.connect(move |()| {
            if r.upgrade().is_some_and(|r| !r.is_loading())
                && let Some(ev) = weak.upgrade()
            {
                ev.quit(0);
            }
        });
        let timeout = Timer::new(&ev);
        timeout.set_single_shot(true);
        let weak = Rc::downgrade(&ev);
        timeout.on_timeout(move |_| {
            if let Some(ev) = weak.upgrade() {
                ev.quit(1);
            }
        });
        timeout.start_with(Duration::from_secs(15))?;
        if ev.run()? != 0 {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Application registry scan timed out",
            ));
        }
        Ok(Self::from_registry(&reg))
    }
}
pub enum Update {
    Catalog(Catalog),
    Error(String),
}
// TODO: Measure burst updates and coalesce complete catalog snapshots without
// losing installation/badge transitions or terminal errors.
pub fn watch() -> io::Result<Receiver<Update>> {
    let (out, rx) = async_channel::unbounded();
    std::thread::Builder::new()
        .name("lawn-launcher-catalog".into())
        .spawn(move || {
            if let Err(e) = watch_inner(&out) {
                let _ = out.try_send(Update::Error(format!("Catalog: {e}")));
            }
        })?;
    Ok(rx)
}
fn watch_inner(out: &Sender<Update>) -> io::Result<()> {
    let ev = EventLoop::new()?;
    let reg = registry(&ev);
    let weak = Rc::downgrade(&reg);
    let sender = out.clone();
    let _sub = reg.changed.connect(move |()| {
        if let Some(reg) = weak.upgrade()
            && !reg.is_loading()
        {
            let _ = sender.try_send(Update::Catalog(Catalog::from_registry(&reg)));
        }
    });
    if !reg.is_loading() {
        let _ = out.try_send(Update::Catalog(Catalog::from_registry(&reg)));
    }
    ev.run()?;
    Ok(())
}
pub fn locale() -> Locale {
    let name = ["LC_ALL", "LC_COLLATE", "LANG"]
        .iter()
        .find_map(|k| env::var(k).ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "C".into());
    Locale::new(&name)
}
pub fn contains(text: &str, needle: &str) -> bool {
    let mapper = icu_casemap::CaseMapper::new();
    let text: String = text.chars().map(|c| mapper.simple_fold(c)).collect();
    let needle: String = needle.chars().map(|c| mapper.simple_fold(c)).collect();
    text.contains(&needle)
}
/// A direct handler spawn is only dispatch, unlike completion of a bounded
/// GIO request. A long-lived application/Bundle handler is never awaited by UI.
pub enum LaunchRequest {
    Direct(Child),
    Gio(Child),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchOutcome {
    Accepted,
    Rejected,
    Unknown,
}
/// Delegate desktop execution to native GIO or the registry-provided Bundle
/// handler argv. Neither raw desktop shell execution nor payload bypass.
// TODO(native): Use a compositor-issued, one-use activation token for the
// exact current Launcher input serial; do not inherit or fabricate one.
pub fn launch(app: &DesktopEntry) -> io::Result<LaunchRequest> {
    if app.bundle {
        let command = app.command();
        let (program, args) = command
            .split_first()
            .ok_or_else(|| io::Error::other("Bundle handler unavailable"))?;
        return Command::new(program)
            .args(args)
            .env_remove("WAYLAND_SOCKET")
            .spawn()
            .map(LaunchRequest::Direct);
    }
    Command::new("gio")
        .arg("launch")
        .arg(&app.path)
        .env_remove("WAYLAND_SOCKET")
        .spawn()
        .map(LaunchRequest::Gio)
}
/// A timeout is unknown, never a definitive failure/retry or badge clear.
// TODO: Check the monotonic deadline before accepting the observed exit;
// exercise scheduler overshoot with a deterministic clock.
pub fn wait_gio_request(child: &mut Child, limit: Duration) -> LaunchOutcome {
    let deadline = std::time::Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    LaunchOutcome::Accepted
                } else {
                    LaunchOutcome::Rejected
                };
            }
            Err(_) => return LaunchOutcome::Unknown,
            Ok(None) => {}
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return LaunchOutcome::Unknown;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(15)));
    }
}
/// Reap process in its own worker, with no UI launch gate and no termination.
pub fn reap_dispatched(mut child: Child) -> io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("lawn-launcher-reap".into())
        .spawn(move || {
            let _ = child.wait();
        })
}

/// Ordinary shortcut creation for an installed .desktop entry. The registry is
/// checked again by the view at click time. No link replacement, no copy or launch.
pub fn send_to_desktop(app: &DesktopEntry) -> io::Result<()> {
    use lawn_toolkit::base::paths::{self, UserDirectory};
    if app.bundle {
        return Err(io::Error::other(
            "Bundle desktop links require a qualified handler",
        ));
    }
    let root = paths::user_directory(UserDirectory::Desktop).canonicalize()?;
    if root == Path::new("/")
        || absolute_env("HOME")
            .and_then(|p| p.canonicalize().ok())
            .as_ref()
            == Some(&root)
    {
        return Err(io::Error::other("Desktop directory disabled or unsafe"));
    }
    create_desktop_link(Path::new(&app.path), &root)
}
fn create_desktop_link(source: &Path, desktop: &Path) -> io::Result<()> {
    use std::{
        ffi::CString,
        fs::OpenOptions,
        os::{
            fd::AsRawFd,
            unix::{
                ffi::OsStrExt,
                fs::{MetadataExt, OpenOptionsExt},
            },
        },
    };
    if !source.is_absolute()
        || !desktop.is_absolute()
        || source.extension().is_none_or(|e| e != "desktop")
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected an installed desktop file and absolute directory",
        ));
    }
    let leaf = source
        .file_name()
        .ok_or_else(|| io::Error::other("Missing desktop filename"))?;
    let source = source.canonicalize()?;
    if !source.metadata()?.is_file() {
        return Err(io::Error::other("Desktop entry is not a regular file"));
    }
    let target = CString::new(source.as_os_str().as_bytes())?;
    let name = CString::new(leaf.as_bytes())?;
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(desktop)?;
    // SAFETY: geteuid has no memory arguments; only the user's selected directory.
    if directory.metadata()?.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Desktop directory belongs to another user",
        ));
    }
    // SAFETY: CStrings own valid bytes, directory descriptor remains open.
    if unsafe { libc::symlinkat(target.as_ptr(), directory.as_raw_fd(), name.as_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_simple_fold_matches_real_cyrillic_and_nonlatin() {
        assert!(contains("РЕДАКТОР", "редактор"));
        assert!(contains("Μικρό", "ΜΙΚΡΌ"));
        assert!(!contains("Straße", "STRASSE")); // Reference uses ICU *simple* folding.
    }
    #[test]
    fn bounded_gio_timeout_is_unknown_does_not_kill_and_another_dispatch_works() {
        let mut first = Command::new("/bin/sleep").arg("0.25").spawn().unwrap();
        assert_eq!(
            wait_gio_request(&mut first, Duration::from_millis(20)),
            LaunchOutcome::Unknown
        );
        // Still running. No kill, retry or false accepted status.
        assert!(first.try_wait().unwrap().is_none());
        let mut next = Command::new("/bin/true").spawn().unwrap();
        assert_eq!(
            wait_gio_request(&mut next, Duration::from_secs(1)),
            LaunchOutcome::Accepted
        );
        assert!(first.wait().unwrap().success());
        let mut reject = Command::new("/bin/false").spawn().unwrap();
        assert_eq!(
            wait_gio_request(&mut reject, Duration::from_secs(1)),
            LaunchOutcome::Rejected
        );
    }
    #[test]
    fn direct_handler_dispatch_reaps_independently_and_does_not_hold_ui_gate() {
        let first = Command::new("/bin/sleep").arg("1").spawn().unwrap();
        let reaper = reap_dispatched(first).unwrap();
        assert!(
            !reaper.is_finished(),
            "direct dispatch must not wait for handler exit"
        );
        // A second real, harmless request is permitted immediately; not waiting
        // for the direct handler's eventual exit.
        let mut next = Command::new("/bin/true").spawn().unwrap();
        assert_eq!(
            wait_gio_request(&mut next, Duration::from_secs(1)),
            LaunchOutcome::Accepted
        );
        reaper.join().unwrap();
    }
    #[test]
    fn desktop_link_only_creates_and_never_replaces() {
        let root =
            std::env::temp_dir().join(format!("lawn-shortcut-fixture-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let d = root.join("desktop");
        std::fs::create_dir(&d).unwrap();
        let source = root.join("test.desktop");
        std::fs::write(&source, b"synthetic; not executed").unwrap();
        let q = d.join("test.desktop");
        std::fs::write(&q, b"sentinel").unwrap();
        assert!(create_desktop_link(&source, &d).is_err());
        assert_eq!(std::fs::read(&q).unwrap(), b"sentinel");
        std::fs::remove_file(&q).unwrap();
        create_desktop_link(&source, &d).unwrap();
        assert_eq!(
            std::fs::read_link(&q).unwrap(),
            source.canonicalize().unwrap()
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
