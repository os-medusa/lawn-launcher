//! One well-known session bus name per provider. No compositor privilege is implied by a bus request.
use crate::{
    Variant,
    provider::{INTERFACE, OBJECT_PATH, Request},
};
use async_channel::Sender;
use zbus::blocking::{Connection, Proxy, connection::Builder};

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
/// Do not auto-activate a different provider. Exact owner observation followed by
/// a non-fallback Show request; if it disappears, return the error, not a second launch.
// TODO: Bound the owner lookup and Show reply; use one GetNameOwner snapshot.
// A missing owner may start the ordinary provider, but an error must not retry.
pub fn show_existing(variant: Variant) -> zbus::Result<bool> {
    let bus = Connection::session()?;
    let daemon = Proxy::new(
        &bus,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )?;
    let owner: bool = daemon.call("NameHasOwner", &(variant.app_id(),))?;
    if !owner {
        return Ok(false);
    }
    let unique: zbus::names::OwnedUniqueName = daemon.call("GetNameOwner", &(variant.app_id(),))?;
    let proxy = Proxy::new(&bus, unique.as_str(), OBJECT_PATH, INTERFACE)?;
    let _: () = proxy.call("Show", &())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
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
