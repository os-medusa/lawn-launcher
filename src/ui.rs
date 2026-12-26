// Copyright 2026 Reion Wong <reionwong@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Standalone GPUI client, adapted from Lawn Dock's ordinary launcher and
//! original launchpad layout. No embedded compositor authority is simulated.
use crate::{
    Mode, Variant,
    catalog::{self, Catalog, Update},
    config::{Paths, Snapshot, ThemePreference},
    metrics::{Direction, Margins, Metrics, Rect, pages_for},
    model::{ALL, FAVORITES, Layout, Model, Row},
    navigation::{Navigation, StableSelection},
    provider::{Change, Request, Visibility},
    service,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Bounds, Context, Entity, FocusHandle, Focusable, Global,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Point, Render, Rgba, Role,
    StatefulInteractiveElement, Styled, Subscription, Task, TitlebarOptions, Window,
    WindowAppearance, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind,
    WindowOptions, div, px, size,
};
use lawn_toolkit::{
    base::i18n::tr,
    ui::{
        color_id::ColorId,
        color_mixer::ColorRecipe,
        icon::{Icon, theme_icon_resolution},
        icon_loader,
        label::{Label, TextAlignment},
        search_field::SearchField,
        text_field::TextField,
        text_field_view::{TextFieldEvent, TextFieldView},
        theme::Theme,
    },
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::Once,
    time::{Duration, Instant},
};

#[derive(Clone)]
enum Event {
    LaunchFinished(String, u64, catalog::LaunchOutcome),
}
struct Session {
    kind: Variant,
    preview: bool,
    fixture: bool,
    model: Model,
    catalog: Catalog,
    loaded: bool,
    paths: Option<Paths>,
    snapshot: Option<Snapshot>,
    theme: ThemePreference,
    home: usize,
    status: Option<String>,
    launching: Option<(String, u64)>,
    events: async_channel::Sender<Event>,
}
impl Session {
    fn new(
        kind: Variant,
        preview: bool,
        fixture: bool,
        events: async_channel::Sender<Event>,
    ) -> std::io::Result<Self> {
        let (paths, snapshot, theme, model) = if fixture {
            (None, None, ThemePreference::System, crate::fixture_model())
        } else {
            let paths = Paths::from_env()?;
            let prefs = paths.load_preferences(kind.app_id())?;
            let snapshot = paths.load_layout()?;
            let model = Model::new(snapshot.layout.clone());
            (Some(paths), Some(snapshot), prefs.theme, model)
        };
        Ok(Self {
            kind,
            preview,
            fixture,
            model,
            catalog: Catalog::default(),
            loaded: fixture,
            paths,
            snapshot,
            theme,
            home: 0,
            status: None,
            launching: None,
            events,
        })
    }
    fn rows(&self) -> Vec<Row> {
        let locale = catalog::locale();
        self.model
            .visible_rows_by(|a, b| locale.compare(a, b), catalog::contains)
    }
    fn restore(&mut self, layout: Layout) {
        let category = self.model.category().to_owned();
        let query = self.model.query().to_owned();
        self.model = Model::new(layout);
        if self.loaded && !self.fixture {
            let locale = catalog::locale();
            self.model
                .reconcile_by(self.catalog.model_apps(), |a, b| locale.compare(a, b));
        }
        self.model.select_category(&category);
        self.model.set_query(&query);
    }
    fn persist(&mut self, previous: Layout) {
        if self.preview || self.model.layout() == &previous {
            return;
        }
        let (Some(paths), Some(snapshot)) = (&self.paths, &self.snapshot) else {
            self.restore(previous);
            self.status = Some(tr("Layout unavailable; changes not saved"));
            return;
        };
        match paths.save_layout(snapshot, self.model.layout()) {
            Ok(new) => {
                self.snapshot = Some(new);
                self.status = None;
            }
            Err(error) => {
                // Do not overwrite a concurrent provider's edits or retry blindly.
                let fresh = paths.load_layout().ok();
                let layout = fresh.as_ref().map(|s| s.layout.clone()).unwrap_or(previous);
                self.snapshot = fresh;
                self.restore(layout);
                self.status = Some(format!(
                    "{}: {error}",
                    tr("Layout not confirmed; reloaded available state")
                ));
            }
        }
    }
    fn edit(&mut self, f: impl FnOnce(&mut Model)) {
        let old = self.model.layout().clone();
        f(&mut self.model);
        self.persist(old);
    }
    fn update_catalog(&mut self, catalog: Catalog) {
        let old = self.model.layout().clone();
        self.catalog = catalog;
        self.loaded = true;
        let locale = catalog::locale();
        self.model
            .reconcile_by(self.catalog.model_apps(), |a, b| locale.compare(a, b));
        self.persist(old);
    }
    fn refresh_layout(&mut self) {
        if self.preview {
            return;
        }
        if let Some(paths) = &self.paths {
            match paths.load_layout() {
                Ok(snapshot) => {
                    let layout = snapshot.layout.clone();
                    self.snapshot = Some(snapshot);
                    self.restore(layout);
                }
                Err(e) => {
                    self.status = Some(format!("{}: {e}", tr("Cannot reload launcher layout")))
                }
            }
        }
    }
    /// Return true only to close the current view after a successful direct dispatch.
    /// GIO completion arrives independently, at most five seconds later.
    fn launch(&mut self, id: &str, generation: u64) -> bool {
        if self.preview {
            let title = self.model.app(id).map_or(id, |a| a.name.as_str());
            self.status = Some(format!(
                "{}: {title}",
                tr("Preview only; no application was launched")
            ));
            return false;
        }
        if self.launching.is_some() {
            return false;
        }
        let Some(app) = self.catalog.get(id) else {
            self.status = Some(tr("Application no longer installed"));
            return false;
        };
        match catalog::launch(app) {
            Ok(catalog::LaunchRequest::Direct(child)) => {
                // The handler may itself be the long-lived application. Spawn
                // success authorizes closing this view, not a real-app-opened
                // claim: leave the new marker until authoritative opened state.
                if let Err(error) = catalog::reap_dispatched(child) {
                    eprintln!("Handler dispatched; cannot start independent reaper: {error}");
                }
                self.status = None;
                true
            }
            Ok(catalog::LaunchRequest::Gio(mut child)) => {
                let key = (id.to_owned(), generation);
                let events = self.events.clone();
                let name = key.0.clone();
                match std::thread::Builder::new()
                    .name("lawn-launcher-gio".into())
                    .spawn(move || {
                        let outcome = catalog::wait_gio_request(&mut child, Duration::from_secs(5));
                        let _ = events.try_send(Event::LaunchFinished(name, generation, outcome));
                        // On timeout/error release UI first; never kill a process or
                        // retry an ambiguously accepted application launch.
                        if outcome == catalog::LaunchOutcome::Unknown {
                            let _ = child.wait();
                        }
                    }) {
                    Ok(_) => {
                        self.launching = Some(key);
                        self.status = Some(tr("Requesting application launch…"));
                    }
                    Err(e) => {
                        self.status =
                            Some(format!("{}: {e}", tr("Launch dispatched; result unknown")));
                    }
                }
                false
            }
            Err(e) => {
                self.status = Some(format!("{}: {e}", tr("Cannot request launch")));
                false
            }
        }
    }
    fn finish_launch(
        &mut self,
        id: &str,
        generation: u64,
        outcome: catalog::LaunchOutcome,
    ) -> bool {
        if self.launching.as_ref().map(|(name, g)| (name.as_str(), *g)) != Some((id, generation)) {
            return false;
        }
        self.launching = None;
        match outcome {
            catalog::LaunchOutcome::Accepted => {
                self.edit(|m| {
                    m.mark_opened(id);
                });
                true
            }
            catalog::LaunchOutcome::Rejected => {
                self.status = Some(tr("Application launch request failed"));
                false
            }
            catalog::LaunchOutcome::Unknown => {
                self.status = Some(tr("Launch request outcome unknown; no automatic retry"));
                false
            }
        }
    }
}
struct Owner {
    session: Rc<RefCell<Session>>,
    visibility: Visibility,
    window: Option<WindowHandle<Launcher>>,
    pending: Option<(u64, Task<()>)>,
}
impl Global for Owner {}
fn window_refresh(cx: &mut App) {
    if let Some(handle) = cx.global::<Owner>().window {
        let _ = handle.update(cx, |v, w, cx| v.reconcile_after_model_change(w, cx));
    }
}
fn request(req: Request, cx: &mut App) {
    let change = cx.global_mut::<Owner>().visibility.request(req);
    match change {
        Change::Nothing => {}
        Change::Activate => {
            if let Some(h) = cx.global::<Owner>().window {
                let _ = h.update(cx, |_, w, _| w.activate_window());
            }
        }
        Change::Close => {
            let (handle, pending) = {
                let o = cx.global_mut::<Owner>();
                (o.window.take(), o.pending.take())
            };
            if let Some((_, task)) = pending {
                task.detach();
            }
            if let Some(h) = handle {
                let _ = h.update(cx, |v, w, _| {
                    v.store_home();
                    w.remove_window();
                });
            }
        }
        Change::Open(generation) => open(generation, cx),
    }
}
fn open(generation: u64, cx: &mut App) {
    let session = cx.global::<Owner>().session.clone();
    let (kind, preview) = {
        let mut s = session.borrow_mut();
        s.refresh_layout();
        s.model.select_category(ALL);
        (s.kind, s.preview)
    };
    let display = cx.primary_display();
    let extent = display.as_ref().map(|d| d.bounds().size);
    let wanted = if kind == Variant::Classic {
        (800., 500.)
    } else {
        (1200., 750.)
    };
    let (width, height) = extent.map_or(wanted, |e| {
        (
            (f32::from(e.width) - 24.).clamp(1., wanted.0),
            (f32::from(e.height) - 24.).clamp(1., wanted.1),
        )
    });
    let bounds = Bounds::centered(
        display.as_ref().map(|d| d.id()),
        size(px(width), px(height)),
        cx,
    );
    let options = WindowOptions {
        window_bounds: Some(if kind == Variant::FullScreen && !preview {
            WindowBounds::Fullscreen(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        }),
        kind: WindowKind::Normal,
        focus: true,
        display_id: display.map(|d| d.id()),
        titlebar: preview.then(|| TitlebarOptions {
            title: Some(kind.title().into()),
            ..Default::default()
        }),
        app_id: Some(kind.app_id().to_owned()),
        window_background: if !preview && kind == Variant::Classic {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Opaque
        },
        ..Default::default()
    };
    let task = cx.open_window(options, move |w, cx| {
        cx.new(|cx| Launcher::new(session, generation, w, cx))
    });
    let wait = cx.spawn(async move |cx| {
        let result = task.await;
        let _ = cx.update(|cx| {
            let current = cx
                .global_mut::<Owner>()
                .visibility
                .complete(generation, result.is_ok());
            if cx
                .global::<Owner>()
                .pending
                .as_ref()
                .is_some_and(|(g, _)| *g == generation)
            {
                if let Some((_, task)) = cx.global_mut::<Owner>().pending.take() {
                    task.detach();
                }
            }
            match result {
                Ok(handle) if current => cx.global_mut::<Owner>().window = Some(handle),
                Ok(handle) => {
                    let _ = handle.update(cx, |_, w, _| w.remove_window());
                }
                Err(error) => eprintln!("Cannot open launcher: {error}"),
            }
        });
    });
    cx.global_mut::<Owner>().pending = Some((generation, wait));
}
fn set_theme(pref: ThemePreference, w: &Window, cx: &mut App) {
    let dark = match pref {
        ThemePreference::Dark => true,
        ThemePreference::Light => false,
        ThemePreference::System => matches!(
            w.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    };
    let mut theme = if dark { Theme::dark() } else { Theme::light() };
    // No dependency on the legacy appearance service, icon theme or settings.
    theme.icon_theme = std::env::var("XDG_ICON_THEME")
        .ok()
        .filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        })
        .unwrap_or_else(|| "hicolor".into());
    Theme::set_current(theme, cx);
}
pub fn run(kind: Variant, mode: Mode) -> Result<(), Box<dyn std::error::Error>> {
    if mode == Mode::List {
        for app in Catalog::discover()?.model_apps() {
            println!("{}\t{}", app.id, app.name);
        }
        return Ok(());
    }
    let preview = matches!(mode, Mode::Preview | Mode::PreviewFixture);
    if !preview && mode == Mode::Show && service::show_existing(kind)? {
        return Ok(());
    }
    if ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
        .into_iter()
        .all(|key| std::env::var_os(key).is_none_or(|value| value.is_empty()))
    {
        return Err("A Wayland session is required to open a launcher window".into());
    }
    let (tx, rx) = async_channel::bounded(32);
    let bus = if preview {
        None
    } else {
        Some(service::register(kind, tx)?)
    };
    let (events_tx, events_rx) = async_channel::unbounded();
    let fixture = mode == Mode::PreviewFixture;
    let session = Rc::new(RefCell::new(Session::new(
        kind, preview, fixture, events_tx,
    )?));
    let catalog_rx = if fixture {
        None
    } else {
        Some(catalog::watch()?)
    };
    gpui_platform::application().run(move |cx: &mut App| {
        lawn_toolkit::ui::init(cx);
        cx.set_global(Owner {
            session,
            visibility: Visibility::default(),
            window: None,
            pending: None,
        });
        // Keep the acquired bus name for the life of the GUI process. Preview never
        // owns a service and can be opened with either provider simultaneously.
        cx.spawn(async move |cx| {
            let _bus = bus;
            while let Ok(r) = rx.recv().await {
                cx.update(|cx| request(r, cx));
            }
        })
        .detach();
        if let Some(rx) = catalog_rx {
            cx.spawn(async move |cx| {
                while let Ok(update) = rx.recv().await {
                    cx.update(|cx| {
                        let session = cx.global::<Owner>().session.clone();
                        match update {
                            Update::Catalog(c) => session.borrow_mut().update_catalog(c),
                            Update::Error(e) => session.borrow_mut().status = Some(e),
                        }
                        window_refresh(cx);
                    });
                }
            })
            .detach();
        }
        cx.spawn(async move |cx| {
            while let Ok(Event::LaunchFinished(id, generation, outcome)) = events_rx.recv().await {
                cx.update(|cx| {
                    let session = cx.global::<Owner>().session.clone();
                    let hide = session.borrow_mut().finish_launch(&id, generation, outcome);
                    if hide && cx.global::<Owner>().visibility.is_current(generation) {
                        request(Request::Hide, cx)
                    } else {
                        window_refresh(cx)
                    }
                });
            }
        })
        .detach();
        if preview {
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
        }
        if mode != Mode::Provider {
            request(Request::Show, cx);
        }
    });
    Ok(())
}

#[derive(Clone)]
enum MenuTarget {
    Item(String),
    Categories,
}
#[derive(Clone)]
struct Menu {
    target: MenuTarget,
    position: Point<Pixels>,
}
#[derive(Clone)]
enum Action {
    Open(String),
    Favorite(String, bool),
    CreateFolder(String),
    Rename(String),
    Ungroup(String),
    RemoveFromFolder(String),
    MoveTo(String, String),
    Desktop(String),
    Category(String),
}
#[derive(Clone)]
struct DragItem {
    id: String,
    label: String,
    generation: u64,
}
struct DragBadge {
    label: String,
}
impl Render for DragBadge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded(px(10.))
            .bg(gpui::rgb(0x407fe8))
            .text_color(gpui::rgb(0xffffff))
            .px(px(12.))
            .py(px(8.))
            .child(self.label.clone())
    }
}
struct Launcher {
    session: Rc<RefCell<Session>>,
    generation: u64,
    focus: FocusHandle,
    search: Entity<TextFieldView>,
    nav: Navigation,
    selected: StableSelection,
    folder: Option<String>,
    folder_page: usize,
    folder_selected: Option<usize>,
    folder_identity: StableSelection,
    rename: Option<(String, Entity<TextFieldView>)>,
    rename_sub: Option<Subscription>,
    menu: Option<Menu>,
    menu_index: usize,
    search_task: Option<Task<()>>,
    scroll: f32,
    last_scroll: Option<Instant>,
    _search_sub: Subscription,
    _release: Subscription,
    _activation: Subscription,
    _appearance: Subscription,
}
impl Launcher {
    fn new(
        session: Rc<RefCell<Session>>,
        generation: u64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        register_glyphs();
        set_theme(session.borrow().theme, w, cx);
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        let search = cx.new(|cx| {
            let mut field = SearchField::new(tr("Search all applications"));
            field.field.font_size = 13.;
            field.style.inset = 12.;
            field.style.gap = 6.;
            field.style.fill = Some(ColorRecipe::new(|p| p.get(ColorId::Text).with_alpha(0.083)));
            field.into_view(w, cx)
        });
        let search_sub = cx.subscribe_in(&search, w, |v, f, e: &TextFieldEvent, w, cx| match e {
            TextFieldEvent::Changed => {
                let value = f.read(cx).field.text().to_owned();
                v.search_task = None;
                v.search_task = Some(cx.spawn(async move |weak, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(150))
                        .await;
                    let _ = weak.update(cx, |v, cx| {
                        v.apply_query(&value);
                        cx.notify();
                    });
                }));
            }
            TextFieldEvent::Accepted => {
                v.flush_query(cx);
                v.activate_selected(w, cx);
            }
            _ => {}
        });
        let release = cx.on_release(move |v, cx| {
            // Neither a stale completion nor a stale view destruction may
            // change the current generation's view or stored home page.
            let o = cx.global_mut::<Owner>();
            if o.visibility.release(generation) {
                v.store_home();
                o.window = None;
            }
        });
        let activation = cx.observe_window_activation(w, |v, w, cx| {
            if v.session.borrow().preview || w.is_window_active() {
                return;
            }
            // Ordinary WM deactivation only. Unlike an embedded shell this
            // does not consume a click outside this process.
            let weak = cx.weak_entity();
            w.defer(cx, move |w, cx| {
                let _ = weak.update(cx, |v, cx| {
                    if !w.is_window_active()
                        && v.menu.is_none()
                        && v.rename.is_none()
                        && v.search.read(cx).context_menu().is_none()
                    {
                        v.store_home();
                        w.remove_window();
                    }
                });
            });
        });
        let appearance =
            cx.observe_window_appearance(w, |v, w, cx| set_theme(v.session.borrow().theme, w, cx));
        let home = session.borrow().home;
        let mut nav = Navigation::default();
        nav.home = home;
        nav.page = home;
        Self {
            session,
            generation,
            focus,
            search,
            nav,
            selected: StableSelection::default(),
            folder: None,
            folder_page: 0,
            folder_selected: None,
            folder_identity: StableSelection::default(),
            rename: None,
            rename_sub: None,
            menu: None,
            menu_index: 0,
            search_task: None,
            scroll: 0.,
            last_scroll: None,
            _search_sub: search_sub,
            _release: release,
            _activation: activation,
            _appearance: appearance,
        }
    }
    fn store_home(&self) {
        let mut s = self.session.borrow_mut();
        s.home = if s.model.category() == ALL && s.model.query().is_empty() {
            self.nav.page
        } else {
            self.nav.home
        };
    }
    fn metrics(&self, w: &Window) -> Metrics {
        let viewport = w.viewport_size();
        let (width, height) = (
            f32::from(viewport.width).round() as i32,
            f32::from(viewport.height).round() as i32,
        );
        if self.session.borrow().kind == Variant::Classic {
            Metrics::classic(width, height)
        } else {
            Metrics::fullscreen(width, height, Margins::default())
        }
    }
    fn apply_query(&mut self, value: &str) {
        self.folder = None;
        self.rename = None;
        self.rename_sub = None;
        self.menu = None;
        let origin_all = self.session.borrow().model.category() == ALL;
        self.session.borrow_mut().model.set_query(value);
        let rows = self.session.borrow().rows();
        self.nav
            .query(!value.trim().is_empty(), rows.len(), origin_all);
        self.selected.capture(&rows, self.nav.selected);
        self.folder_identity.clear();
    }
    fn flush_query(&mut self, cx: &App) {
        self.search_task = None;
        let value = self.search.read(cx).field.text().to_owned();
        if self.session.borrow().model.query() != value.trim() {
            self.apply_query(&value);
        }
    }
    fn select_category(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        let was_all = self.session.borrow().model.category() == ALL;
        self.session.borrow_mut().model.select_category(id);
        self.nav.category(was_all, id == ALL);
        self.selected.clear();
        self.folder_identity.clear();
        self.folder = None;
        self.menu = None;
        self.search_task = None;
        self.search.update(cx, |f, cx| f.set_text("", w, cx));
        w.focus(&self.focus, cx);
        cx.notify();
    }
    fn activate(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if self
            .session
            .borrow()
            .model
            .row(id)
            .is_some_and(|r| r.is_folder())
        {
            self.folder = Some(id.to_owned());
            self.folder_page = 0;
            self.folder_selected = None;
            self.folder_identity.clear();
            self.rename = None;
            self.rename_sub = None;
            w.focus(&self.focus, cx);
        } else {
            let hide = self.session.borrow_mut().launch(id, self.generation);
            if hide {
                self.store_home();
                w.remove_window();
            }
        }
        cx.notify();
    }
    fn reconcile_after_model_change(&mut self, w: &Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.menu_index = 0;
        let m = self.metrics(w);
        let cap = m.page_count.max(1) as usize;
        let rows = self.session.borrow().rows();
        self.nav.clamp(rows.len(), cap);
        self.nav.selected = self.selected.resolve(&rows, self.nav.page, cap);
        if let Some(id) = self.folder.clone() {
            let folder = self
                .session
                .borrow()
                .model
                .row(&id)
                .filter(|r| r.is_folder());
            if let Some(row) = folder {
                let (_, fcap) = folder_capacity(&m);
                self.folder_page = self
                    .folder_page
                    .min(pages_for(row.children.len(), fcap).saturating_sub(1));
                self.folder_selected =
                    self.folder_identity
                        .resolve(&row.children, self.folder_page, fcap);
            } else {
                self.folder = None;
                self.rename = None;
                self.rename_sub = None;
                self.folder_selected = None;
                self.folder_identity = StableSelection::Invalidated;
            }
        }
        cx.notify();
    }
    fn activate_selected(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let m = self.metrics(w);
        let row = if let Some(folder) = self.folder.clone() {
            let row = self
                .session
                .borrow()
                .model
                .row(&folder)
                .filter(|r| r.is_folder());
            let Some(row) = row else {
                self.folder = None;
                self.rename = None;
                self.rename_sub = None;
                self.folder_selected = None;
                self.folder_identity = StableSelection::Invalidated;
                cx.notify();
                return;
            };
            let (_, cap) = folder_capacity(&m);
            self.folder_page = self
                .folder_page
                .min(pages_for(row.children.len(), cap).saturating_sub(1));
            self.folder_selected =
                self.folder_identity
                    .enter(&row.children, self.folder_page, cap, false);
            self.folder_selected
                .and_then(|index| row.children.get(index).cloned())
        } else {
            let s = self.session.borrow();
            let rows = s.rows();
            let cap = m.page_count.max(1) as usize;
            self.nav.clamp(rows.len(), cap);
            self.nav.selected =
                self.selected
                    .enter(&rows, self.nav.page, cap, !s.model.query().is_empty());
            self.nav.selected.and_then(|i| rows.get(i).cloned())
        };
        if let Some(row) = row {
            self.activate(&row.id, w, cx);
        }
    }
    fn rename(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.session.borrow().model.row(id) else {
            return;
        };
        let field = cx.new(|cx| {
            let mut f = TextField::default();
            f.set_text(row.name);
            TextFieldView::new(f, w, cx)
        });
        let id = id.to_owned();
        let sub = cx.subscribe_in(&field, w, |v, field, e: &TextFieldEvent, w, cx| {
            if matches!(
                e,
                TextFieldEvent::Accepted | TextFieldEvent::EditingFinished
            ) {
                let value = field.read(cx).field.text().to_owned();
                if let Some((id, _)) = v.rename.take() {
                    v.session.borrow_mut().edit(|m| {
                        m.rename_folder(&id, &value);
                    });
                }
                v.rename_sub = None;
                w.focus(&v.focus, cx);
                cx.notify();
            }
        });
        self.folder = Some(id.clone());
        self.rename = Some((id, field.clone()));
        self.rename_sub = Some(sub);
        w.focus(&field.read(cx).focus_handle(cx), cx);
        cx.notify();
    }
    fn menu_rows(&self, target: &MenuTarget) -> Vec<(String, Action)> {
        let s = self.session.borrow();
        let model = &s.model;
        let mut out = vec![];
        match target {
            MenuTarget::Categories => {
                for id in model.categories() {
                    out.push((category_label(&id), Action::Category(id)));
                }
            }
            MenuTarget::Item(id) => {
                let Some(row) = model.row(id) else { return out };
                out.push((tr("Open"), Action::Open(id.clone())));
                if !model.filtered() {
                    if row.is_folder() {
                        out.push((tr("Rename"), Action::Rename(id.clone())));
                        out.push((tr("Ungroup"), Action::Ungroup(id.clone())));
                    } else {
                        if model.folder_of(id).is_some() {
                            out.push((
                                tr("Remove from Folder"),
                                Action::RemoveFromFolder(id.clone()),
                            ))
                        } else {
                            out.push((tr("New Folder"), Action::CreateFolder(id.clone())))
                        }
                        for f in model
                            .ordered_rows()
                            .into_iter()
                            .filter(|r| r.is_folder() && model.folder_of(id) != Some(r.id.as_str()))
                        {
                            out.push((
                                format!("{}: {}", tr("Move to Folder"), f.name),
                                Action::MoveTo(id.clone(), f.id),
                            ));
                        }
                    }
                }
                if !row.is_folder() && (s.fixture || s.catalog.get(id).is_some_and(|a| !a.bundle)) {
                    out.push((tr("Send to Desktop"), Action::Desktop(id.clone())));
                }
                if s.kind.has_categories() && !row.is_folder() {
                    let value = !model.is_favorite(id);
                    out.push((
                        tr(if value {
                            "Add to Favorites"
                        } else {
                            "Remove from Favorites"
                        }),
                        Action::Favorite(id.clone(), value),
                    ));
                }
            }
        }
        out
    }
    fn menu_action(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        match action {
            Action::Open(id) => self.activate(&id, w, cx),
            Action::Category(id) => self.select_category(&id, w, cx),
            Action::Favorite(id, value) => self.session.borrow_mut().edit(|m| {
                m.set_favorite(&id, value);
            }),
            Action::CreateFolder(id) => {
                let mut created = None;
                self.session.borrow_mut().edit(|m| {
                    let name = m.new_folder_name(&tr("New Folder"));
                    created = m.create_folder(&id, &name);
                });
                if let Some(id) = created {
                    self.rename(&id, w, cx)
                }
            }
            Action::Rename(id) => self.rename(&id, w, cx),
            Action::Ungroup(id) => {
                self.session.borrow_mut().edit(|m| {
                    m.ungroup(&id);
                });
                self.folder = None;
            }
            Action::RemoveFromFolder(id) => self.session.borrow_mut().edit(|m| {
                m.remove_from_folder(&id);
            }),
            Action::MoveTo(id, folder) => self.session.borrow_mut().edit(|m| {
                m.move_to_folder(&id, &folder);
            }),
            Action::Desktop(id) => {
                let mut s = self.session.borrow_mut();
                if s.preview {
                    s.status = Some(tr("Preview only; no desktop link was created"));
                } else if let Some(app) = s.catalog.get(&id) {
                    let result = catalog::send_to_desktop(app);
                    s.status = Some(match result {
                        Ok(()) => tr("Desktop link created"),
                        Err(e) => format!("{}: {e}", tr("Cannot create desktop link")),
                    });
                }
            }
        }
        self.reconcile_after_model_change(w, cx);
    }
    fn open_menu(&mut self, target: MenuTarget, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.menu = Some(Menu { target, position });
        self.menu_index = 0;
        cx.notify();
    }
    fn key(&mut self, e: &gpui::KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let key = k.key.as_str();
        if key == "escape" {
            if self.menu.take().is_some() {
            } else if self.rename.take().is_some() {
                self.rename_sub = None;
                w.focus(&self.focus, cx);
            } else if self.folder.take().is_some() {
                self.folder_selected = None;
                w.focus(&self.focus, cx);
            } else {
                self.store_home();
                w.remove_window();
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if let Some(menu) = self.menu.clone() {
            let items = self.menu_rows(&menu.target);
            match key {
                "up" => self.menu_index = self.menu_index.saturating_sub(1),
                "down" => {
                    self.menu_index = (self.menu_index + 1).min(items.len().saturating_sub(1))
                }
                "enter" | "return" | "space" => {
                    if let Some((_, action)) = items.get(self.menu_index) {
                        self.menu_action(action.clone(), w, cx);
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.rename.is_some() {
            if key == "tab" {
                w.focus(&self.focus, cx);
                cx.stop_propagation();
            }
            return;
        }
        if key == "tab"
            && let Some(id) = self.folder.clone()
        {
            self.rename(&id, w, cx);
            cx.stop_propagation();
            return;
        }
        let metrics = self.metrics(w);
        let dir = match key {
            "left" => Some(Direction::Left),
            "right" => Some(Direction::Right),
            "up" => Some(Direction::Up),
            "down" => Some(Direction::Down),
            _ => None,
        };
        let search_focused = self.search.read(cx).focus_handle(cx).is_focused(w);
        if let Some(dir) = dir {
            // Preserve native text-caret left/right while the field is focused.
            if search_focused && matches!(key, "left" | "right") {
                return;
            }
            self.flush_query(cx);
            if let Some(id) = &self.folder {
                if let Some(f) = self.session.borrow().model.row(id) {
                    let (cols, cap) = folder_capacity(&metrics);
                    self.folder_page = self
                        .folder_page
                        .min(pages_for(f.children.len(), cap).saturating_sub(1));
                    self.folder_selected =
                        self.folder_identity
                            .resolve(&f.children, self.folder_page, cap);
                    if let Some(i) = crate::metrics::move_selection(
                        self.folder_selected,
                        self.folder_page,
                        f.children.len(),
                        cols,
                        cap,
                        dir,
                    ) {
                        self.folder_selected = Some(i);
                        self.folder_page = i / cap;
                        self.folder_identity.capture(&f.children, Some(i));
                    }
                }
            } else {
                let rows = self.session.borrow().rows();
                let cap = metrics.page_count.max(1) as usize;
                self.nav.clamp(rows.len(), cap);
                self.nav.selected = self.selected.resolve(&rows, self.nav.page, cap);
                self.nav
                    .arrow(dir, rows.len(), metrics.columns as usize, cap);
                self.selected.capture(&rows, self.nav.selected);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if matches!(key, "enter" | "return" | "numpadenter" | "keypadenter") {
            self.flush_query(cx);
            self.activate_selected(w, cx);
            cx.stop_propagation();
            return;
        }
        if key == "f4" && self.session.borrow().kind.has_categories() {
            self.open_menu(MenuTarget::Categories, gpui::point(px(20.), px(44.)), cx);
            cx.stop_propagation();
            return;
        }
        if key == "tab" && self.folder.is_none() {
            w.focus(&self.search.read(cx).focus_handle(cx), cx);
            cx.stop_propagation();
            return;
        }
        if !search_focused
            && self.folder.is_none()
            && !k.modifiers.control
            && !k.modifiers.alt
            && !k.modifiers.platform
        {
            let fallback = (k.key.chars().count() == 1).then_some(k.key.as_str());
            if let Some(text) = k
                .key_char
                .as_deref()
                .or(fallback)
                .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
            {
                let value = format!("{}{text}", self.search.read(cx).field.text());
                self.search.update(cx, |f, cx| f.set_text(value, w, cx));
                w.focus(&self.search.read(cx).focus_handle(cx), cx);
                cx.stop_propagation();
                cx.notify();
            }
        }
    }
    fn wheel(&mut self, e: &gpui::ScrollEvent, w: &Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        if self
            .last_scroll
            .is_none_or(|t| now.duration_since(t) > Duration::from_millis(250))
        {
            self.scroll = 0.;
        }
        self.last_scroll = Some(now);
        let delta = e.delta.pixel_delta(px(40.));
        let x = f32::from(delta.x);
        let y = f32::from(delta.y);
        self.scroll += if x.abs() > y.abs() { x } else { y };
        if self.scroll.abs() >= 120. {
            let next = self.scroll < 0.;
            self.scroll = 0.;
            let m = self.metrics(w);
            if let Some(id) = &self.folder {
                if let Some(row) = self.session.borrow().model.row(id) {
                    let (_, cap) = folder_capacity(&m);
                    self.folder_page = (if next {
                        self.folder_page + 1
                    } else {
                        self.folder_page.saturating_sub(1)
                    })
                    .min(pages_for(row.children.len(), cap).saturating_sub(1));
                    self.folder_selected = None;
                    self.folder_identity.clear();
                }
            } else {
                let total = self.session.borrow().rows().len();
                let candidate = if next {
                    self.nav.page + 1
                } else {
                    self.nav.page.saturating_sub(1)
                };
                self.nav.set_page(candidate, total, m.page_count as usize);
                self.selected.clear();
            }
            cx.stop_propagation();
            cx.notify();
        }
    }
    fn drop_item(
        &mut self,
        drag: &DragItem,
        target: &str,
        rect: Rect,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if drag.generation != self.generation
            || drag.id == target
            || self.session.borrow().model.filtered()
        {
            return;
        }
        let x = f32::from(w.mouse_position().x);
        let center =
            x > rect.x as f32 + rect.w as f32 * 0.25 && x < rect.x as f32 + rect.w as f32 * 0.75;
        self.session.borrow_mut().edit(|m| {
            if center && m.folder_of(&drag.id).is_none() && m.folder_of(target).is_none() {
                if m.row(target).is_some_and(|r| r.is_folder()) {
                    m.move_to_folder(&drag.id, target);
                } else if !m.row(&drag.id).is_some_and(|r| r.is_folder()) {
                    let label = m.new_folder_name(&tr("New Folder"));
                    m.merge_named(&drag.id, target, &label);
                } else {
                    m.reorder(&drag.id, Some(target));
                }
            } else {
                m.reorder(&drag.id, Some(target));
            }
        });
        cx.stop_propagation();
        self.reconcile_after_model_change(w, cx);
    }
}
fn folder_capacity(m: &Metrics) -> (usize, usize) {
    let columns = m.columns.clamp(1, 4) as usize;
    (columns, columns * (m.rows - 1).max(1) as usize)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CategoryGlyph {
    id: &'static str,
    label: &'static str,
    drawing: &'static str,
}
const FAVORITE_GLYPH: CategoryGlyph = CategoryGlyph {
    id: "Favorites",
    label: "Favorites",
    drawing: r#"<path d="m12 3 2.7 5.5 6.1.9-4.4 4.3 1 6.1-5.4-2.9-5.4 2.9 1-6.1-4.4-4.3 6.1-.9z"/>"#,
};
const ALL_GLYPH: CategoryGlyph = CategoryGlyph {
    id: "All",
    label: "All applications",
    drawing: r#"<path d="M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z"/>"#,
};
const GROUPS: &[CategoryGlyph] = &[
    CategoryGlyph {
        id: "AudioVideo",
        label: "Multimedia",
        drawing: r#"<path d="M9 17V6l10-2v11M9 8l10-2"/><ellipse cx="6.5" cy="17" rx="2.5" ry="2"/><ellipse cx="16.5" cy="15" rx="2.5" ry="2"/>"#,
    },
    CategoryGlyph {
        id: "Development",
        label: "Development",
        drawing: r#"<path d="m7.5 7-5 5 5 5m9-10 5 5-5 5m-3-13-3 16"/>"#,
    },
    CategoryGlyph {
        id: "Education",
        label: "Education",
        drawing: r#"<path d="m2 9 10-5 10 5-10 5zM6 11v5q6 5 12 0v-5m3-1v7"/>"#,
    },
    CategoryGlyph {
        id: "Game",
        label: "Games",
        drawing: r#"<path d="M8 7h8q3 0 4 4l1 5q1 5-3 3l-4-3h-4l-4 3q-4 2-3-3l1-5q1-4 4-4zM6 11.5h4m-2-2v4m7-2h.15m2.5 2h.15"/>"#,
    },
    CategoryGlyph {
        id: "Graphics",
        label: "Graphics",
        drawing: r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="m4 18 6-7 4 4 2-2 4 4"/><circle cx="16" cy="9" r="1"/>"#,
    },
    CategoryGlyph {
        id: "Network",
        label: "Internet",
        drawing: r#"<circle cx="12" cy="12" r="9"/><ellipse cx="12" cy="12" rx="4" ry="9"/><path d="M3 12h18"/>"#,
    },
    CategoryGlyph {
        id: "Office",
        label: "Office",
        drawing: r#"<path d="M6 3h8l4 4v14H6zM14 3v5h4M9 12h6m-6 4h6"/>"#,
    },
    CategoryGlyph {
        id: "Science",
        label: "Science",
        drawing: r#"<path d="M9 3h6m-5 0v6L4.2 18q-1.3 3 1.5 3h12.6q2.8 0 1.5-3L14 9V3M7 15h10"/>"#,
    },
    CategoryGlyph {
        id: "HealthFitness",
        label: "Health and fitness",
        drawing: r#"<path d="M12 20 4 12q-4-5 0-8 4-3 8 2 4-5 8-2 4 3 0 8zM7 11h3l1-2 2 5 1-3h3"/>"#,
    },
    CategoryGlyph {
        id: "Settings",
        label: "Settings",
        drawing: r#"<path d="M4 7h5m5 0h6M4 17h9m5 0h2"/><circle cx="11.5" cy="7" r="2.5"/><circle cx="15.5" cy="17" r="2.5"/>"#,
    },
    CategoryGlyph {
        id: "System",
        label: "System",
        drawing: r#"<rect x="3" y="4" width="18" height="13" rx="2"/><path d="M8 21h8m-4-4v4m-7-10h4l2-3 2.5 6 2-3h3.5"/>"#,
    },
    CategoryGlyph {
        id: "Utility",
        label: "Utilities",
        drawing: r#"<path d="M20 4a5 5 0 0 1-6.4 6.6l-7.9 8q-2.6 2.5-4.1-.1-1-1.5.8-3.3l8.1-7.4A5 5 0 0 1 17 2.5l-3 3 2.7 2.1z"/>"#,
    },
    CategoryGlyph {
        id: "Other",
        label: "Other",
        drawing: r#"<rect x="3" y="5" width="18" height="14" rx="3"/><path d="M7.5 12h.2m4.2 0h.2m4.2 0h.2"/>"#,
    },
];
fn glyph_name(category: CategoryGlyph) -> String {
    format!("lawn-launcher-nav-{}", category.id)
}
fn register_glyphs() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(||for c in [FAVORITE_GLYPH,ALL_GLYPH].into_iter().chain(GROUPS.iter().copied()){let svg=format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><g fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{}</g></svg>"#,c.drawing);Icon::register_glyph(glyph_name(c),svg.into_bytes());});
}
fn category_glyph(id: &str) -> CategoryGlyph {
    [FAVORITE_GLYPH, ALL_GLYPH]
        .into_iter()
        .chain(GROUPS.iter().copied())
        .find(|c| c.id == id)
        .unwrap_or(ALL_GLYPH)
}
fn category_label(id: &str) -> String {
    tr(category_glyph(id).label)
}
fn place(d: gpui::Div, r: Rect) -> gpui::Div {
    d.absolute()
        .left(px(r.x as f32))
        .top(px(r.y as f32))
        .w(px(r.w.max(0) as f32))
        .h(px(r.h.max(0) as f32))
}
fn label(text: impl Into<String>, font: i32, weight: i32, w: &Window, cx: &App) -> gpui::Div {
    let mut label = Label::new(text);
    label.set_font_size(font as f64);
    label.set_weight(weight);
    label.set_vertically_centered(true);
    label.element(w, cx)
}
fn center_label(text: impl Into<String>, font: i32, w: &Window, cx: &App) -> gpui::Div {
    let mut label = Label::new(text);
    label.set_font_size(font as f64);
    label.set_text_alignment(TextAlignment::Center);
    label.set_vertically_centered(true);
    label.element(w, cx)
}
fn app_icon(row: &Row, icon_size: i32, w: &Window, cx: &App) -> AnyElement {
    let theme = Theme::current(cx);
    let scale = w.scale_factor();
    let primary = theme_icon_resolution(&theme.icon_theme, &row.icon, icon_size, f64::from(scale));
    let fallback = theme_icon_resolution(
        "hicolor",
        "application-x-executable",
        icon_size,
        f64::from(scale),
    );
    match icon_loader::provider_source(
        primary,
        fallback,
        (icon_size as f32 * scale).round().max(1.) as u32,
    ) {
        Some(image) => gpui::img(image)
            .size(px(icon_size as f32))
            .into_any_element(),
        None => div()
            .size(px(icon_size as f32))
            .rounded(px(8.))
            .bg(Rgba::from(theme.text.with_alpha(0.10)))
            .into_any_element(),
    }
}
impl Launcher {
    fn category_button(
        &self,
        id: &str,
        height: i32,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::current(cx).clone();
        let selected = self.session.borrow().model.query().is_empty()
            && self.session.borrow().model.category() == id;
        let target = id.to_owned();
        let icon = glyph_name(category_glyph(id));
        let el = div()
            .id(format!("category-{id}"))
            .role(Role::Button)
            .aria_selected(selected)
            .relative()
            .h(px(height as f32))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(10.))
            .rounded(px(7.))
            .cursor_pointer()
            .hover(move |s| s.bg(Rgba::from(theme.highlight.with_alpha(0.11))))
            .child(Icon::new(icon, 20.).element(cx))
            .child(
                label(
                    category_label(id),
                    13,
                    if selected { 600 } else { 400 },
                    w,
                    cx,
                )
                .flex_1(),
            )
            .on_click(cx.listener(move |v, _, w, cx| v.select_category(&target, w, cx)));
        if selected {
            el.bg(Rgba::from(theme.highlight.with_alpha(0.20)))
                .child(
                    div()
                        .absolute()
                        .left(px(2.))
                        .top(px((height - 14) as f32 / 2.))
                        .w(px(3.))
                        .h(px(14.))
                        .rounded(px(1.5))
                        .bg(Rgba::from(theme.highlight)),
                )
                .into_any_element()
        } else {
            el.into_any_element()
        }
    }
    fn tile(
        &self,
        row: &Row,
        rect: Rect,
        m: &Metrics,
        selected: bool,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::current(cx).clone();
        let icon = if row.is_folder() {
            let sub = (m.icon_size / 3).max(1);
            div()
                .size(px(m.icon_size as f32))
                .rounded(px((m.icon_size / 5).max(4) as f32))
                .bg(Rgba::from(theme.text.with_alpha(0.12)))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_center()
                .gap(px(2.))
                .children(row.children.iter().take(4).map(|a| app_icon(a, sub, w, cx)))
                .into_any_element()
        } else {
            app_icon(row, m.icon_size, w, cx)
        };
        let mut text = Label::new(row.name.clone());
        text.set_font_size(m.label_pixel_size as f64);
        text.set_fixed_line_height(m.label_line_height as f64);
        text.set_wrap(true);
        text.set_maximum_line_count(if self.session.borrow().kind == Variant::Classic {
            2
        } else {
            1
        });
        text.set_text_alignment(TextAlignment::Center);
        let id = row.id.clone();
        let menu_id = id.clone();
        let target = id.clone();
        let drag = DragItem {
            id: id.clone(),
            label: row.name.clone(),
            generation: self.generation,
        };
        let label_height = m.label_line_height
            * if self.session.borrow().kind == Variant::Classic {
                2
            } else {
                1
            };
        let mut tile = place(
            div(),
            Rect::new(
                rect.x + (rect.w - m.selection_width) / 2,
                rect.y,
                m.selection_width,
                rect.h,
            ),
        )
        .id(format!("app-{}", row.id))
        .role(Role::Button)
        .aria_label(row.name.clone())
        .aria_selected(selected)
        .rounded(px((m.icon_size / 5).max(4) as f32))
        .cursor_pointer()
        .hover(move |s| s.bg(Rgba::from(theme.text.with_alpha(0.10))))
        .flex()
        .flex_col()
        .items_center()
        .pt(px(m.cell_padding_v.max(0) as f32))
        .gap(px(m.cell_spacing as f32))
        .child(
            div()
                .relative()
                .size(px(m.icon_size as f32))
                .child(icon)
                .when(row.new_installed, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(1.))
                            .right(px(1.))
                            .size(px(9.))
                            .rounded(px(4.5))
                            .bg(Rgba::from(theme.highlight)),
                    )
                }),
        )
        .child(
            text.element(w, cx)
                .w(px((m.selection_width - 4).max(1) as f32))
                .h(px(label_height as f32))
                .overflow_hidden(),
        )
        .on_click(cx.listener(move |v, _, w, cx| v.activate(&id, w, cx)))
        .on_mouse_up(
            MouseButton::Right,
            cx.listener(move |v, e: &gpui::MouseUpEvent, _, cx| {
                cx.stop_propagation();
                v.open_menu(MenuTarget::Item(menu_id.clone()), e.position, cx);
            }),
        );
        if selected {
            tile = tile.bg(Rgba::from(theme.text.with_alpha(0.13)));
        }
        if !self.session.borrow().model.filtered() {
            tile = tile
                .on_drag(drag, |item, _, _, cx| {
                    cx.new(|_| DragBadge {
                        label: item.label.clone(),
                    })
                })
                .on_drop(cx.listener(move |v, item: &DragItem, w, cx| {
                    v.drop_item(item, &target, rect, w, cx)
                }));
        }
        tile.into_any_element()
    }
    fn folder_panel(
        &mut self,
        id: &str,
        m: &Metrics,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let row = self.session.borrow().model.row(id)?;
        let theme = Theme::current(cx).clone();
        let (columns, cap) = folder_capacity(m);
        let pages = pages_for(row.children.len(), cap).max(1);
        self.folder_page = self.folder_page.min(pages - 1);
        self.folder_selected = self
            .folder_identity
            .resolve(&row.children, self.folder_page, cap);
        let rows = cap / columns;
        let cw = m.cell_width.min((m.content.w / columns as i32).max(1));
        let ch = m.cell_height;
        let panelw = (cw * columns as i32 + 36).min(m.width - 16).max(1);
        let panelh = (ch * rows as i32 + 68).min(m.height - 16).max(1);
        let rect = Rect::new(
            (m.width - panelw) / 2,
            (m.height - panelh) / 2,
            panelw,
            panelh,
        );
        let mut panel = place(div(), rect)
            .id("folder-panel")
            .occlude()
            .rounded(px(18.))
            .bg(Rgba::from(theme.second_background));
        panel = if let Some((_, field)) = &self.rename {
            panel.child(
                div()
                    .absolute()
                    .top(px(8.))
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(field.clone()),
            )
        } else {
            let folder = id.to_owned();
            panel.child(
                center_label(row.name, 18, w, cx)
                    .absolute()
                    .top(px(10.))
                    .w_full()
                    .h(px(30.))
                    .id("folder-title")
                    .cursor_pointer()
                    .on_click(cx.listener(move |v, _, w, cx| v.rename(&folder, w, cx))),
            )
        };
        let start = self.folder_page * cap;
        for (i, child) in row.children.iter().skip(start).take(cap).enumerate() {
            let r = Rect::new(
                (panelw - cw * columns as i32) / 2 + (i % columns) as i32 * cw,
                42 + (i / columns) as i32 * ch,
                cw,
                ch,
            );
            panel =
                panel.child(self.tile(child, r, m, self.folder_selected == Some(start + i), w, cx));
        }
        if pages > 1 {
            let mut dots = div()
                .absolute()
                .bottom(px(8.))
                .w_full()
                .flex()
                .justify_center()
                .gap(px(8.));
            for p in 0..pages {
                dots = dots.child(
                    div()
                        .id(("folder-page", p))
                        .size(px(9.))
                        .rounded(px(4.5))
                        .bg(Rgba::from(theme.text.with_alpha(
                            if p == self.folder_page { 0.85 } else { 0.28 },
                        )))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.folder_page = p;
                            v.folder_selected = None;
                            v.folder_identity.clear();
                            cx.notify();
                        })),
                );
            }
            panel = panel.child(dots);
        }
        Some(
            div()
                .absolute()
                .size_full()
                .occlude()
                .child(
                    div()
                        .id("folder-dismiss")
                        .absolute()
                        .size_full()
                        .bg(Rgba::from(theme.text.with_alpha(0.15)))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.folder = None;
                            v.rename = None;
                            v.rename_sub = None;
                            cx.notify();
                        })),
                )
                .child(panel)
                .into_any_element(),
        )
    }
}

impl Render for Launcher {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let m = self.metrics(w);
        let theme = Theme::current(cx).clone();
        let (kind, preview, rows, category, searching, categories, loaded, status) = {
            let s = self.session.borrow();
            (
                s.kind,
                s.preview,
                s.rows(),
                s.model.category().to_owned(),
                !s.model.query().is_empty(),
                s.model.categories(),
                s.loaded,
                s.status.clone(),
            )
        };
        let capacity = (m.page_count as usize).max(1);
        let pages = pages_for(rows.len(), capacity);
        self.nav.clamp(rows.len(), capacity);
        self.nav.selected = self.selected.resolve(&rows, self.nav.page, capacity);
        let mut root = div()
            .id("lawn-launcher")
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .bg(Rgba::from(if !preview && kind == Variant::Classic {
                theme.second_background.with_alpha(0.95)
            } else {
                theme.second_background
            }))
            .rounded(px(if kind == Variant::Classic { 18. } else { 0. }))
            .capture_key_down(cx.listener(|v, e: &gpui::KeyDownEvent, w, cx| v.key(e, w, cx)))
            .on_scroll(cx.listener(|v, e: &gpui::ScrollEvent, w, cx| v.wheel(e, w, cx)));
        if kind == Variant::Classic {
            let title = if searching {
                tr("Search results")
            } else if category == ALL {
                tr("My apps")
            } else {
                category_label(&category)
            };
            if m.sidebar.w > 0 {
                let mut sidebar = place(div(), m.sidebar).flex().flex_col();
                sidebar = sidebar
                    .child(self.category_button(FAVORITES, 35, w, cx))
                    .child(div().h(px(13.)).flex_none())
                    .child(
                        label(tr("Categories"), 15, 600, w, cx)
                            .h(px(m.grid_header.h as f32))
                            .pl(px(4.))
                            .flex_none(),
                    );
                sidebar = sidebar.child(
                    div()
                        .id("category-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(
                            categories
                                .iter()
                                .filter(|id| id.as_str() != FAVORITES)
                                .map(|id| self.category_button(id, 34, w, cx)),
                        ),
                );
                root = root
                    .child(sidebar)
                    .child(place(label(title, 15, 600, w, cx), m.grid_header));
            } else {
                let rect = Rect::new(
                    m.grid_header.x,
                    m.grid_header.y,
                    190.min(m.grid_header.w),
                    m.grid_header.h,
                );
                root = root.child(
                    place(div(), rect)
                        .id("compact-categories")
                        .rounded(px(7.))
                        .bg(Rgba::from(theme.text.with_alpha(0.07)))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(7.))
                        .cursor_pointer()
                        .child(Icon::new(glyph_name(category_glyph(&category)), 18.).element(cx))
                        .child(label(category_label(&category), 13, 400, w, cx).flex_1())
                        .child(Icon::new("chevron-down", 12.).element(cx))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|v, e: &gpui::MouseUpEvent, _, cx| {
                                cx.stop_propagation();
                                v.open_menu(MenuTarget::Categories, e.position, cx);
                            }),
                        ),
                );
            }
        }
        // Actual cells and root order, not a name-sorted substitute.
        if rows.is_empty() {
            let message = if !loaded {
                tr("Loading applications…")
            } else if searching {
                tr("Not found")
            } else if category == FAVORITES {
                tr("No favorites")
            } else {
                tr("No applications")
            };
            root = root.child(place(
                center_label(message, m.not_found_pixel_size, w, cx),
                m.grid_area,
            ));
        } else {
            for (i, row) in rows
                .iter()
                .skip(self.nav.page * capacity)
                .take(capacity)
                .enumerate()
            {
                root = root.child(self.tile(
                    row,
                    m.cell_rect(i),
                    &m,
                    self.nav.selected == Some(self.nav.page * capacity + i),
                    w,
                    cx,
                ));
            }
        }
        if pages > 1 {
            let mut dots = place(div(), m.indicator_row)
                .flex()
                .items_center()
                .justify_center()
                .gap(px(9.));
            let first = self.nav.page.saturating_sub(4).min(pages.saturating_sub(9));
            for page in first..(first + 9).min(pages) {
                let total = rows.len();
                let dot = m.indicator_dot_size;
                dots = dots.child(
                    div()
                        .id(("page", page))
                        .role(Role::Button)
                        .aria_selected(page == self.nav.page)
                        .aria_label(format!("{} {}", tr("Page"), page + 1))
                        .cursor_pointer()
                        .size(px((dot + 7) as f32))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(div().size(px(dot as f32)).rounded(px(dot as f32 / 2.)).bg(
                            Rgba::from(theme.text.with_alpha(if page == self.nav.page {
                                0.85
                            } else {
                                0.28
                            })),
                        ))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.nav.set_page(page, total, capacity);
                            v.selected.clear();
                            v.menu = None;
                            cx.notify();
                        })),
                );
            }
            root = root.child(dots);
        }
        // Use Toolkit's real editable field (native IME and selection). The
        // pinned Toolkit's width/height are intrinsic; exact source resizing
        // requires the later field primitive extension, not a painted fake.
        root = root.child(
            place(div(), m.search_row)
                .flex()
                .items_center()
                .justify_center()
                .child(self.search.clone()),
        );
        if let Some(status) = status {
            root = root.child(
                div()
                    .absolute()
                    .left(px(m.content.x as f32))
                    .right(px(m.outer_margin_h as f32))
                    .bottom(px((m.search_field_height + 8) as f32))
                    .rounded(px(7.))
                    .bg(Rgba::from(theme.second_background))
                    .px(px(8.))
                    .py(px(4.))
                    .child(status),
            );
        }
        if let Some(id) = self.folder.clone() {
            if let Some(panel) = self.folder_panel(&id, &m, w, cx) {
                root = root.child(panel)
            } else {
                self.folder = None;
                self.rename = None;
                self.rename_sub = None;
            }
        }
        if let Some(menu) = self.menu.clone() {
            let items = self.menu_rows(&menu.target);
            let menuw = 220.min(m.width - 12).max(1);
            let menuh = (items.len() as i32 * 30 + 12).min(m.height - 12).max(1);
            let x = f32::from(menu.position.x)
                .min((m.width - menuw - 6) as f32)
                .max(6.);
            let y = f32::from(menu.position.y)
                .min((m.height - menuh - 6) as f32)
                .max(6.);
            let mut body = div()
                .id("context-body")
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(menuw as f32))
                .h(px(menuh as f32))
                .rounded(px(10.))
                .bg(Rgba::from(theme.second_background))
                .shadow_md()
                .p(px(6.))
                .overflow_y_scroll()
                .occlude();
            for (i, (name, action)) in items.into_iter().enumerate() {
                let mut row = div()
                    .id(("context-choice", i))
                    .h(px(30.))
                    .w_full()
                    .rounded(px(6.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(Rgba::from(theme.text.with_alpha(0.10))))
                    .child(name)
                    .on_click(cx.listener(move |v, _, w, cx| v.menu_action(action.clone(), w, cx)));
                if i == self.menu_index {
                    row = row.bg(Rgba::from(theme.highlight.with_alpha(0.18)));
                }
                body = body.child(row);
            }
            root = root
                .child(
                    div()
                        .id("menu-dismiss")
                        .absolute()
                        .size_full()
                        .occlude()
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|v, _, _, cx| {
                                v.menu = None;
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                )
                .child(body);
        }
        if kind == Variant::FullScreen && !preview {
            // Source fullscreen dismisses blank background; ordinary xdg
            // fullscreen still provides no trusted compositor overlay semantics.
            root = root.on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, e: &gpui::MouseUpEvent, w, _| {
                    if v.folder.is_some()
                        || v.menu.is_some()
                        || v.session.borrow().launching.is_some()
                    {
                        return;
                    }
                    let m = v.metrics(w);
                    let pos = (f32::from(e.position.x), f32::from(e.position.y));
                    let hit = |r: Rect| {
                        pos.0 >= r.x as f32
                            && pos.0 < r.right() as f32
                            && pos.1 >= r.y as f32
                            && pos.1 < r.bottom() as f32
                    };
                    let len = v.session.borrow().rows().len();
                    let cap = m.page_count as usize;
                    let occupied = len.saturating_sub(v.nav.page * cap).min(cap);
                    if !hit(m.search_row)
                        && !hit(m.indicator_row)
                        && !(0..occupied).any(|i| hit(m.cell_rect(i)))
                    {
                        v.store_home();
                        w.remove_window();
                    }
                }),
            );
        }
        root
    }
}
