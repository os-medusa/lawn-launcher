// SPDX-License-Identifier: BSD-3-Clause
//! No auto-start on Hide, no well-known-name retarget after an owner lookup,
//! and no second opening after a timeout or any ambiguous method result.
use crate::{INTERFACE, OBJECT_PATH, Variant};
use std::{future::Future, io, time::Duration};
use zbus::{Connection, Error, Message, names::OwnedUniqueName};

const DAEMON: &str = "org.freedesktop.DBus";
const DAEMON_PATH: &str = "/org/freedesktop/DBus";
const MISSING: &str = "org.freedesktop.DBus.Error.ServiceUnknown";
const UNOWNED: &str = "org.freedesktop.DBus.Error.NameHasNoOwner";

async fn bounded<T>(call: impl Future<Output = zbus::Result<T>>) -> zbus::Result<T> {
    futures_lite::future::or(call, async {
        async_io::Timer::after(Duration::from_secs(5)).await;
        Err(io::Error::new(io::ErrorKind::TimedOut, "launcher request timed out").into())
    })
    .await
}
fn is(e: &Error, name: &str) -> bool {
    matches!(e, Error::MethodError(n, _, _) if n.as_str() == name)
}
fn check(allowed: &impl Fn() -> bool) -> zbus::Result<()> {
    allowed().then_some(()).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::Interrupted,
            "Dock or session authority changed",
        )
        .into()
    })
}
async fn owner(bus: &Connection, provider: Variant) -> zbus::Result<Option<OwnedUniqueName>> {
    match bounded(bus.call_method(
        Some(DAEMON),
        DAEMON_PATH,
        Some(DAEMON),
        "GetNameOwner",
        &(provider.app_id(),),
    ))
    .await
    {
        Ok(message) => Ok(Some(message.body().deserialize()?)),
        Err(e) if is(&e, UNOWNED) => Ok(None),
        Err(e) => Err(e),
    }
}
async fn call(bus: &Connection, owner: &OwnedUniqueName, method: &str) -> zbus::Result<()> {
    let message: Message = bounded(bus.call_method(
        Some(owner.as_str()),
        OBJECT_PATH,
        Some(INTERFACE),
        method,
        &(),
    ))
    .await?;
    message.body().deserialize::<()>()
}
async fn hide(
    bus: &Connection,
    provider: Variant,
    allowed: &impl Fn() -> bool,
) -> zbus::Result<()> {
    check(allowed)?;
    if let Some(unique) = owner(bus, provider).await? {
        check(allowed)?;
        // If this exact connection vanished, there is no UI left for it to hide.
        match call(bus, &unique, "Hide").await {
            Err(e) if is(&e, MISSING) || is(&e, UNOWNED) => (),
            other => other?,
        }
    }
    Ok(())
}
pub async fn hide_running(bus: &Connection, allowed: impl Fn() -> bool) -> zbus::Result<()> {
    for provider in Variant::ALL {
        hide(bus, provider, &allowed).await?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dispatch {
    Sent,
    UninstalledDefault,
}

pub async fn toggle(
    bus: &Connection,
    selection: Option<Variant>,
    allowed: impl Fn() -> bool,
) -> zbus::Result<Dispatch> {
    let chosen = selection.unwrap_or_default();
    check(&allowed)?;
    let selected = match owner(bus, chosen).await? {
        Some(unique) => unique,
        None => {
            check(&allowed)?;
            // The activation file starts an initially hidden provider. No fallback
            // after timeout: the broker may still finish starting the service.
            let res = bounded(bus.call_method(
                Some(DAEMON),
                DAEMON_PATH,
                Some(DAEMON),
                "StartServiceByName",
                &(chosen.app_id(), 0u32),
            ))
            .await;
            match res {
                Ok(msg) => {
                    let _: u32 = msg.body().deserialize()?;
                }
                Err(e) if is(&e, MISSING) && selection.is_none() => {
                    hide(bus, chosen.other(), &allowed).await?;
                    return Ok(Dispatch::UninstalledDefault);
                }
                Err(e) => return Err(e),
            }
            owner(bus, chosen).await?.ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotConnected,
                    "activated launcher lost its bus name",
                )
            })?
        }
    };
    hide(bus, chosen.other(), &allowed).await?;
    check(&allowed)?;
    call(bus, &selected, "Toggle").await?;
    Ok(Dispatch::Sent)
}

/// An explicit refresh, not a polling loop. Neither call starts a provider.
pub async fn registered(bus: &Connection) -> zbus::Result<[bool; 2]> {
    let active =
        bounded(bus.call_method(Some(DAEMON), DAEMON_PATH, Some(DAEMON), "ListNames", &())).await?;
    let activation = bounded(bus.call_method(
        Some(DAEMON),
        DAEMON_PATH,
        Some(DAEMON),
        "ListActivatableNames",
        &(),
    ))
    .await?;
    let active: Vec<String> = active.body().deserialize()?;
    let activation: Vec<String> = activation.body().deserialize()?;
    Ok(Variant::ALL.map(|v| {
        active
            .iter()
            .chain(activation.iter())
            .any(|n| n == v.app_id())
    }))
}
