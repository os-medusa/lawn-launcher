// SPDX-License-Identifier: BSD-3-Clause
//! Read-only session appearance. Preserve the user's explicit launcher
//! light/dark setting while following the desktop's icons, fonts and accent.
use crate::config::ThemePreference;
use gpui::{App, Global, WindowAppearance};
use lawn_toolkit::{
    base::{
        dbus::{Bus, Connection},
        dbus_types::VariantMap,
    },
    ui::{
        appearance::{AppearanceWatcher, SERVICE, theme_from_properties},
        icon::reload_theme_icons,
        theme::Theme,
    },
};

#[derive(Default)]
struct Overrides(Option<VariantMap>);
impl Global for Overrides {}

fn fallback(appearance: WindowAppearance) -> Theme {
    if matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    ) {
        Theme::dark()
    } else {
        Theme::light()
    }
}

pub(super) fn sync(pref: ThemePreference, appearance: WindowAppearance, cx: &mut App) {
    let fallback = fallback(appearance);
    let mut next = match cx.try_global::<Overrides>().and_then(|o| o.0.as_ref()) {
        None => fallback,
        Some(props) => theme_from_properties(&fallback, props),
    };
    let dark = match pref {
        ThemePreference::System => next.dark_mode,
        ThemePreference::Dark => true,
        ThemePreference::Light => false,
    };
    if dark != next.dark_mode {
        let palette = if dark { Theme::dark() } else { Theme::light() };
        next.dark_mode = dark;
        next.background = palette.background;
        next.second_background = palette.second_background;
        next.alternate_background = palette.alternate_background;
        next.text = palette.text;
        next.disabled_text = palette.disabled_text;
        next.highlighted_text = palette.highlighted_text;
    }
    if Theme::current(cx) != &next {
        if Theme::current(cx).icon_theme != next.icon_theme {
            reload_theme_icons();
        }
        Theme::set_current(next, cx);
    }
}

pub(super) fn install(pref: ThemePreference, cx: &mut App) {
    cx.set_global(Overrides::default());
    sync(pref, cx.window_appearance(), cx);
    // Service replacement supersedes in-flight settings from the old owner.
    cx.spawn(async move |cx| {
        let Ok(bus) = Connection::open(Bus::Session).await else {
            return;
        };
        let (send, owners) = async_channel::bounded(1);
        let Ok(_subscription) = bus
            .watch_name(SERVICE, move |owner| {
                let _ = send.force_send(owner.to_owned());
            })
            .await
        else {
            return;
        };
        let apply = |cx: &mut gpui::AsyncApp, props| {
            let _ = cx.update(|cx| {
                cx.global_mut::<Overrides>().0 = props;
                sync(pref, cx.window_appearance(), cx);
            });
        };
        let mut owner = owners.recv().await;
        while let Ok(name) = owner {
            apply(cx, None);
            if name.is_empty() {
                owner = owners.recv().await;
                continue;
            }
            let Ok(watch) = AppearanceWatcher::new(&bus).await else {
                owner = owners.recv().await;
                continue;
            };
            loop {
                let next = futures_lite::future::or(async { Err(owners.recv().await) }, async {
                    Ok(watch.wait_for_settings().await)
                })
                .await;
                match next {
                    Err(next) => {
                        owner = next;
                        break;
                    }
                    Ok(Ok(props)) => apply(cx, Some(props)),
                    Ok(Err(_)) => {
                        apply(cx, None);
                        owner = owners.recv().await;
                        break;
                    }
                }
            }
        }
        apply(cx, None);
    })
    .detach();
}
