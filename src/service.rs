//! One well-known session bus name per provider. No compositor privilege is implied by a bus request.
use crate::{
    Variant,
    provider::{INTERFACE, OBJECT_PATH, Request},
};
use async_channel::Sender;
use std::time::Duration;
use zbus::{
    Error,
    blocking::{Connection, connection::Builder},
    names::OwnedUniqueName,
};

const DAEMON: &str = "org.freedesktop.DBus";
const DAEMON_PATH: &str = "/org/freedesktop/DBus";
const UNOWNED: &str = "org.freedesktop.DBus.Error.NameHasNoOwner";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

struct Wire {
    sender: Sender<Request>,
}
impl Wire {
    fn enqueue(&self, request: Request) -> zbus::fdo::Result<()> {
        self.sender
            .try_send(request)
            .map_err(|_| zbus::fdo::Error::Failed("Launcher UI unavailable or busy".into()))
    }
}
#[zbus::interface(name = "ru.medusium.lawn.Launcher1")]
impl Wire {
    #[zbus(name = "Show")]
    fn show(&self) -> zbus::fdo::Result<()> {
        self.enqueue(Request::Show)
    }
    #[zbus(name = "Hide")]
    fn hide(&self) -> zbus::fdo::Result<()> {
        self.enqueue(Request::Hide)
    }
    #[zbus(name = "Toggle")]
    fn toggle(&self) -> zbus::fdo::Result<()> {
        self.enqueue(Request::Toggle)
    }
}
pub fn register(variant: Variant, sender: Sender<Request>) -> zbus::Result<Connection> {
    Builder::session()?
        .allow_name_replacements(false)
        .replace_existing_names(false)
        .name(variant.app_id())?
        .serve_at(OBJECT_PATH, Wire { sender })?
        .build()
}
// Use the same one-lookup, unique-destination policy as LauncherSelection.
// Merely losing the well-known name is never permission to start a replacement
// after a Show attempt, including when its result is unknown.
fn get_owner(bus: &Connection, variant: Variant) -> zbus::Result<Option<OwnedUniqueName>> {
    match bus.call_method(
        Some(DAEMON),
        DAEMON_PATH,
        Some(DAEMON),
        "GetNameOwner",
        &(variant.app_id(),),
    ) {
        Ok(message) => Ok(Some(message.body().deserialize()?)),
        Err(Error::MethodError(name, _, _)) if name.as_str() == UNOWNED => Ok(None),
        Err(error) => Err(error),
    }
}

fn show_owner(bus: &Connection, owner: &OwnedUniqueName) -> zbus::Result<()> {
    let message = bus.call_method(
        Some(owner.as_str()),
        OBJECT_PATH,
        Some(INTERFACE),
        "Show",
        &(),
    )?;
    message.body().deserialize::<()>()
}

fn show_existing_on(bus: &Connection, variant: Variant) -> zbus::Result<bool> {
    let Some(owner) = get_owner(bus, variant)? else {
        return Ok(false);
    };
    show_owner(bus, &owner)?;
    Ok(true)
}

/// Only the bus daemon's exact NameHasNoOwner reply allows a new startup.
/// Each lookup/Show method reply has a finite timeout; connection setup is
/// not covered by that timeout. Owner loss, rejection or an unknown
/// response from the exact observed connection is an error, not a second launch.
pub fn show_existing(variant: Variant) -> zbus::Result<bool> {
    let bus = Builder::session()?
        .method_timeout(REQUEST_TIMEOUT)
        .build()?;
    show_existing_on(&bus, variant)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use zbus::blocking::Proxy;

    // Both ignored tests can run in one explicitly isolated session bus.
    static PRIVATE_BUS_TEST: Mutex<()> = Mutex::new(());

    struct SlowWire {
        admitted: Sender<()>,
        release: async_channel::Receiver<()>,
    }
    #[zbus::interface(name = "ru.medusium.lawn.Launcher1")]
    impl SlowWire {
        #[zbus(name = "Show")]
        async fn show(&self) -> zbus::fdo::Result<()> {
            self.admitted.try_send(()).unwrap();
            self.release
                .recv()
                .await
                .map_err(|_| zbus::fdo::Error::Failed("fixture closed".into()))
        }
    }

    #[test]
    #[ignore = "requires explicitly created private dbus-run-session (not user's ambient session)"]
    fn private_bus_two_names_one_interface() {
        assert_eq!(
            std::env::var("LAWN_LAUNCHER_TEST_PRIVATE_BUS").as_deref(),
            Ok("1")
        );
        let _guard = PRIVATE_BUS_TEST.lock().unwrap();
        let (a, ar) = async_channel::bounded(4);
        let (b, br) = async_channel::bounded(4);
        let _classic = register(Variant::Classic, a).unwrap();
        let _full = register(Variant::FullScreen, b).unwrap();
        let (duplicate, duplicate_rx) = async_channel::bounded(4);
        assert!(register(Variant::Classic, duplicate).is_err());
        assert!(duplicate_rx.is_empty());
        let c = Connection::session().unwrap();
        for (variant, method, expected, receiver) in [
            (Variant::Classic, "Show", Request::Show, &ar),
            (Variant::FullScreen, "Toggle", Request::Toggle, &br),
            (Variant::Classic, "Hide", Request::Hide, &ar),
        ] {
            let p = Proxy::new(&c, variant.app_id(), OBJECT_PATH, INTERFACE).unwrap();
            let _: () = p.call(method, &()).unwrap();
            assert_eq!(receiver.try_recv().unwrap(), expected);
        }
        assert!(ar.is_empty() && br.is_empty());
        assert!(show_existing(Variant::Classic).unwrap());
        assert_eq!(ar.try_recv().unwrap(), Request::Show);
    }

    #[test]
    #[ignore = "requires explicitly created private dbus-run-session (not user's ambient session)"]
    fn private_bus_show_existing_exact_owner_and_bounded_results() {
        assert_eq!(
            std::env::var("LAWN_LAUNCHER_TEST_PRIVATE_BUS").as_deref(),
            Ok("1")
        );
        let _guard = PRIVATE_BUS_TEST.lock().unwrap();
        let (other_tx, other_rx) = async_channel::bounded(2);
        let other = register(Variant::FullScreen, other_tx).unwrap();
        let bus = Builder::session()
            .unwrap()
            .method_timeout(Duration::from_secs(1))
            .build()
            .unwrap();
        assert_eq!(bus.method_timeout(), Some(Duration::from_secs(1)));

        // Only an exact absent GetNameOwner result permits startup. The other
        // provider already exists but must not receive a request.
        assert!(!show_existing(Variant::Classic).unwrap());
        assert!(other_rx.is_empty());

        let (first_tx, first_rx) = async_channel::bounded(1);
        let first = register(Variant::Classic, first_tx).unwrap();
        let original = get_owner(&bus, Variant::Classic).unwrap().unwrap();
        assert_eq!(Some(&original), first.unique_name());
        assert!(show_existing(Variant::Classic).unwrap());
        assert_eq!(first_rx.try_recv().unwrap(), Request::Show);
        assert!(first_rx.is_empty() && other_rx.is_empty());

        // A real D-Bus error is not a missing service and is never retried.
        assert!(show_existing_on(&bus, Variant::Classic).unwrap());
        let rejected = show_existing_on(&bus, Variant::Classic).unwrap_err();
        assert!(
            matches!(rejected, Error::MethodError(name, _, _) if name.as_str() == "org.freedesktop.DBus.Error.Failed")
        );
        assert_eq!(first_rx.try_recv().unwrap(), Request::Show);
        assert!(first_rx.is_empty() && other_rx.is_empty());

        // Simulate an owner disappearing precisely between lookup and Show.
        // Its replacement now owns the well-known name, but the exact unique
        // destination must yield an error rather than reach the replacement.
        assert!(first.release_name(Variant::Classic.app_id()).unwrap());
        first.close().unwrap();
        let (replacement_tx, replacement_rx) = async_channel::bounded(2);
        let replacement = register(Variant::Classic, replacement_tx).unwrap();
        let current = get_owner(&bus, Variant::Classic).unwrap().unwrap();
        assert_ne!(original, current);
        // Exact stale helper is the same path called by show_existing_on.
        assert!(show_owner(&bus, &original).is_err());
        assert!(replacement_rx.is_empty() && other_rx.is_empty());
        assert!(show_existing_on(&bus, Variant::Classic).unwrap());
        assert_eq!(replacement_rx.try_recv().unwrap(), Request::Show);
        assert!(replacement.release_name(Variant::Classic.app_id()).unwrap());
        replacement.close().unwrap();

        // This real service accepts exactly one method call but refuses to
        // respond until the watchdog releases it. Without a finite client
        // timeout the call would succeed after five seconds, failing the test
        // instead of hanging the test harness forever.
        let (admitted_tx, admitted_rx) = async_channel::bounded(2);
        let (release_tx, release_rx) = async_channel::bounded(1);
        let slow = Builder::session()
            .unwrap()
            .name(Variant::Classic.app_id())
            .unwrap()
            .serve_at(
                OBJECT_PATH,
                SlowWire {
                    admitted: admitted_tx,
                    release: release_rx,
                },
            )
            .unwrap()
            .build()
            .unwrap();
        let (watchdog_tx, watchdog_rx) = std::sync::mpsc::channel();
        let watchdog = std::thread::spawn(move || {
            let _ = watchdog_rx.recv_timeout(Duration::from_secs(5));
            let _ = release_tx.try_send(());
        });
        let result = show_existing_on(&bus, Variant::Classic);
        let _ = watchdog_tx.send(());
        watchdog.join().unwrap();
        assert!(
            matches!(result, Err(Error::InputOutput(error)) if error.kind() == std::io::ErrorKind::TimedOut)
        );
        admitted_rx.try_recv().unwrap();
        assert!(admitted_rx.is_empty() && other_rx.is_empty());
        slow.close().unwrap();
        other.close().unwrap();
    }
}
