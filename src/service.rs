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
    use zbus::blocking::Proxy;
    #[test]
    #[ignore = "requires explicitly created private dbus-run-session (not user's ambient session)"]
    fn private_bus_two_names_one_interface() {
        assert_eq!(
            std::env::var("LAWN_LAUNCHER_TEST_PRIVATE_BUS").as_deref(),
            Ok("1")
        );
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
}
