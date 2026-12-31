//! Standalone GPUI client, adapted from Lawn Dock's ordinary launcher and
//! original launchpad layout. No embedded compositor authority is simulated.
use crate::{
    Mode, Variant,
    catalog::{self, Catalog, Update},
    cell_motion::{self, FolderPulse, MergeAnimation, PreviewFrame, SlotSpring},
    config::{Paths, Snapshot, ThemePreference},
    drag::{DragTiming, DropTarget, TimedAction},
    folder::{self, BoxF, FolderGeometry, FolderMotion},
    indicator::{Indicator, IndicatorGeometry},
    metrics::{Direction, Margins, Metrics, Rect, pages_for},
    model::{ALL, FAVORITES, Layout, Model, Row},
    motion::{PageMotion, SwipeEnd, SwipeSource},
    navigation::{Navigation, StableSelection},
    provider::{Change, Request, Visibility},
    service,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Bounds, Context, Entity, FocusHandle, Focusable, Global,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Point, Render, Rgba, Role,
    StatefulInteractiveElement, Styled, Subscription, Task, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowHandle, WindowKind,
    WindowOptions, div, px, size,
};
use lawn_toolkit::{
    base::i18n::tr,
    ui::{
        color_id::ColorId,
        color_mixer::ColorRecipe,
        controls::Button,
        geometry::Color,
        icon::{Icon, theme_icon_resolution},
        icon_loader,
        input::{FieldFrame, InputEvent, InputMode, InputState},
        label::{Label, TextAlignment},
        search_field::SearchFieldStyle,
        theme::Theme,
    },
};
#[path = "appearance.rs"]
mod appearance;
use std::{
    cell::RefCell,
    collections::BTreeMap,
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
    drag_base: Option<(u64, Layout)>,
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
            drag_base: None,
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
        if self.preview || self.drag_base.is_some() || self.model.layout() == &previous {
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
    fn begin_drag(&mut self, generation: u64, id: &str) -> bool {
        if self.drag_base.is_some() || self.model.row(id).is_none() {
            return false;
        }
        let base = self.model.layout().clone();
        if !self.model.begin_reorder() {
            return false;
        }
        self.drag_base = Some((generation, base));
        true
    }
    fn finish_drag(&mut self, generation: u64, keep: bool) {
        if self
            .drag_base
            .as_ref()
            .is_none_or(|(g, _)| *g != generation)
        {
            return;
        }
        let (_, base) = self.drag_base.take().unwrap();
        self.model.end_reorder(keep);
        // Persist only final structure; concurrent catalog/new/favorites edits
        // survived Model::end_reorder and must not be lost on cancellation.
        self.persist(base);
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
    // TODO: Reload a resident provider's own theme on explicit Show, retaining
    // the last valid value; appearance callbacks must use that same preference.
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
    // TODO: Fence the launch notice and model refresh to the exact request
    // and view generation, without suppressing a valid badge update.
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
// TODO(native): The compositor owns visibility generations, input dismissal,
// keyboard grab and revocation on lock, session/output loss or host replacement.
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
                let _ = h.update(cx, |v, w, cx| {
                    v.cancel_drag(w, cx);
                    v.store_home();
                    w.remove_window();
                });
            }
        }
        Change::Open(generation) => open(generation, cx),
    }
}
// TODO(native): Replace the normal system-window path with an admitted
// compositor-owned Launcher layer. Keep Preview ordinary.
fn open(generation: u64, cx: &mut App) {
    let session = cx.global::<Owner>().session.clone();
    let (kind, preview) = {
        let mut s = session.borrow_mut();
        if let Some((g, _)) = s.drag_base.as_ref() {
            let g = *g;
            s.finish_drag(g, false);
        }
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
    // TODO(native): Consume one authoritative output/workarea/resting-Dock
    // snapshot and its configured placement; no centered fallback in native mode.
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
        // TODO(native): Use the authorized Launcher stacking band under Dock;
        // a normal toplevel or generic overlay is not a proper system menu.
        kind: WindowKind::Normal,
        focus: true,
        display_id: display.map(|d| d.id()),
        titlebar: preview.then(|| TitlebarOptions {
            title: Some(kind.title().into()),
            ..Default::default()
        }),
        window_decorations: (!preview).then_some(WindowDecorations::Client),
        is_movable: preview,
        is_resizable: preview,
        is_minimizable: preview,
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
    appearance::sync(pref, w.appearance(), cx);
}
pub fn run(kind: Variant, mode: Mode) -> Result<(), Box<dyn std::error::Error>> {
    if mode == Mode::List {
        for app in Catalog::discover()?.model_apps() {
            println!("{}\t{}", app.id, app.name);
        }
        return Ok(());
    }
    let preview = matches!(mode, Mode::Preview | Mode::PreviewFixture);
    // TODO(native): Route Apps/Super to the exact admitted host; a D-Bus name
    // or queue ACK is not readiness or permission to show an ordinary window.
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
        // TODO: The deterministic fixture must use explicit stock appearance
        // without reading or subscribing to the ambient session bus.
        appearance::install(session.borrow().theme, cx);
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
    _release: Subscription,
}
#[derive(Clone, Debug)]
struct PaintedCell {
    id: String,
    slot: BoxF,
    base_slot: BoxF,
    icon: BoxF,
    folder: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum IndicatorOwner {
    Root,
    Folder(String),
}
struct LiveDrag {
    id: String,
    serial: u64,
    timing: DragTiming,
    position: Point<Pixels>,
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
struct RenameDraft {
    folder: String,
    state: Entity<InputState>,
    frame: Entity<FieldFrame<InputMode>>,
}
struct Launcher {
    session: Rc<RefCell<Session>>,
    generation: u64,
    focus: FocusHandle,
    search: Entity<InputState>,
    search_frame: Entity<FieldFrame<InputMode>>,
    nav: Navigation,
    selected: StableSelection,
    motion: PageMotion,
    frame_pending: bool,
    painted_extent: (i32, i32),
    painted_root_tiles: Vec<(f64, f64, f64, f64)>,
    painted_cells: Vec<PaintedCell>,
    painted_folder_panel: Option<BoxF>,
    folder_motion: FolderMotion,
    root_indicator: Indicator,
    folder_indicator: Indicator,
    indicator_owner: Option<IndicatorOwner>,
    painted_root_indicator: Option<IndicatorGeometry>,
    painted_folder_indicator: Option<IndicatorGeometry>,
    folder_pulses: BTreeMap<String, FolderPulse>,
    painted_previews: BTreeMap<String, PreviewFrame>,
    #[cfg(feature = "interaction-tests")]
    painted_marks: Rc<RefCell<BTreeMap<String, (BoxF, BoxF, f64, usize)>>>,
    // Keyed by root/folder identity and app ID, never a shifting index.
    cell_springs: BTreeMap<(Option<String>, String), SlotSpring>,
    pending_cell_moves: BTreeMap<(Option<String>, String), (BoxF, BoxF)>,
    folder_pages: PageMotion,
    closing_folder: Option<String>,
    drag: Option<LiveDrag>,
    drag_serial: u64,
    drag_task: Option<Task<()>>,
    folder: Option<String>,
    folder_page: usize,
    folder_selected: Option<usize>,
    folder_identity: StableSelection,
    rename: Option<RenameDraft>,
    rename_sub: Option<Subscription>,
    menu: Option<Menu>,
    menu_index: usize,
    search_task: Option<Task<()>>,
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
        let placeholder = tr("Search all applications");
        let search = cx.new(|cx| InputState::new(w, cx).placeholder(placeholder.clone()));
        let search_frame = cx.new(|cx| {
            FieldFrame::search(&search, placeholder, cx)
                .search_style(SearchFieldStyle {
                    inset: 12.,
                    gap: 6.,
                    fill: Some(ColorRecipe::new(|p| p.get(ColorId::Text).with_alpha(0.083))),
                    ..Default::default()
                })
                .font_size(px(13.))
        });
        let search_sub = cx.subscribe_in(&search, w, |v, f, e: &InputEvent, w, cx| match e {
            InputEvent::Change => {
                let value = f.read(cx).value().to_string();
                v.search_task = None;
                v.search_task = Some(cx.spawn(async move |weak, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(150))
                        .await;
                    let _ = weak.update(cx, |v, cx| {
                        v.apply_query(&value, cx.background_executor().now());
                        cx.notify();
                    });
                }));
            }
            InputEvent::PressEnter { .. } if !f.read(cx).is_composing() => {
                v.flush_query(cx);
                v.activate_selected(w, cx);
            }
            _ => {}
        });
        let release = cx.on_release(move |v, cx| {
            v.session.borrow_mut().finish_drag(generation, false);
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
                        && v.drag.is_none()
                        && v.menu.is_none()
                        && v.rename.is_none()
                        && v.search_frame.read(cx).context_menu(cx).is_none()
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
            search_frame,
            nav,
            selected: StableSelection::default(),
            motion: PageMotion::new(0.0, 0),
            frame_pending: false,
            painted_extent: (0, 0),
            painted_root_tiles: Vec::new(),
            painted_cells: Vec::new(),
            painted_folder_panel: None,
            folder_motion: FolderMotion::default(),
            root_indicator: Indicator::default(),
            folder_indicator: Indicator::default(),
            indicator_owner: None,
            painted_root_indicator: None,
            painted_folder_indicator: None,
            folder_pulses: BTreeMap::new(),
            painted_previews: BTreeMap::new(),
            #[cfg(feature = "interaction-tests")]
            painted_marks: Rc::new(RefCell::new(BTreeMap::new())),
            cell_springs: BTreeMap::new(),
            pending_cell_moves: BTreeMap::new(),
            folder_pages: PageMotion::new(0., 0),
            closing_folder: None,
            drag: None,
            drag_serial: 0,
            drag_task: None,
            folder: None,
            folder_page: 0,
            folder_selected: None,
            folder_identity: StableSelection::default(),
            rename: None,
            rename_sub: None,
            menu: None,
            menu_index: 0,
            search_task: None,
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
    fn sync_motion(&mut self, m: &Metrics, total: usize, now: Instant) {
        let capacity = m.page_count.max(1) as usize;
        let pages = pages_for(total, capacity);
        self.nav.clamp(total, capacity);
        self.motion.set_layout(m.width.max(1) as f64, pages, now);
        if !self.motion.swiping() && self.motion.page() != Some(self.nav.page) && pages > 0 {
            self.motion.jump_to_page(self.nav.page, now);
        }
    }
    fn turn_page(&mut self, page: usize, w: &Window, cx: &mut Context<Self>) {
        let m = self.metrics(w);
        let total = self.session.borrow().rows().len();
        let now = cx.background_executor().now();
        self.sync_motion(&m, total, now);
        self.motion.go_to_page(page, now);
        self.nav.set_page(
            self.motion.page().unwrap_or(0),
            total,
            m.page_count.max(1) as usize,
        );
        self.selected.clear();
        self.menu = None;
        cx.notify();
    }
    fn schedule_frame(&mut self, w: &Window, cx: &mut Context<Self>) {
        // One frame callback only while a slide is active, none when idle.
        if (self.motion.animating()
            || self.folder_motion.animating()
            || self.folder_pages.animating()
            || self.root_indicator.animating()
            || self.folder_indicator.animating()
            || !self.folder_pulses.is_empty()
            || !self.cell_springs.is_empty())
            && !self.frame_pending
        {
            self.frame_pending = true;
            let weak = cx.weak_entity();
            w.on_next_frame(move |_, cx| {
                let _ = weak.update(cx, |v, cx| {
                    v.frame_pending = false;
                    cx.notify();
                });
            });
        }
    }
    /// Hit testing is bound to the last actual rendered/clipped positions,
    /// including during a slide. A newer clock sample is not a painted frame.
    fn root_tile_hit(&self, x: f64, y: f64) -> bool {
        self.painted_root_tiles
            .iter()
            .any(|&(left, top, right, bottom)| x >= left && x < right && y >= top && y < bottom)
    }
    fn background_hit(&mut self, point: Point<Pixels>, w: &Window, now: Instant) -> bool {
        if self.indicator_owner.is_some()
            || self.folder.is_some()
            || self.closing_folder.is_some()
            || self.drag.is_some()
            || self.menu.is_some()
            || self.rename.is_some()
        {
            return false;
        }
        let m = self.metrics(w);
        if self.painted_extent != (m.width, m.height) {
            return false;
        }
        let total = self.session.borrow().rows().len();
        self.sync_motion(&m, total, now);
        let x = f32::from(point.x) as f64;
        let y = f32::from(point.y) as f64;
        !point_in(m.search_row, x, y)
            && !point_in(m.indicator_row, x, y)
            && !point_in(m.sidebar, x, y)
            && !point_in(m.grid_header, x, y)
            && !self.root_tile_hit(x, y)
    }
    fn pointer_down(&mut self, e: &gpui::MouseDownEvent, w: &Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if self.folder.is_some() && self.drag.is_none() && self.menu.is_none() {
            let (x, y) = (
                f32::from(e.position.x) as f64,
                f32::from(e.position.y) as f64,
            );
            if self.painted_folder_panel.is_some_and(|r| r.contains(x, y))
                && !self
                    .painted_cells
                    .iter()
                    .any(|c| c.folder.is_some() && c.slot.contains(x, y))
                && self.rename.is_none()
            {
                if self.folder_pages.begin_swipe(SwipeSource::Pointer, x, now) {
                    cx.stop_propagation();
                }
            }
            return;
        }
        if self.background_hit(e.position, w, now)
            && self
                .motion
                .begin_swipe(SwipeSource::Pointer, f32::from(e.position.x) as f64, now)
        {
            cx.stop_propagation();
        }
    }
    fn pointer_move(&mut self, e: &gpui::MouseMoveEvent, w: &Window, cx: &mut Context<Self>) {
        if self.folder_pages.pressed() {
            let now = cx.background_executor().now();
            if e.pressed_button != Some(MouseButton::Left) {
                self.cancel_pointer(w, cx);
                return;
            }
            if self.folder_pages.update_swipe(
                SwipeSource::Pointer,
                f32::from(e.position.x) as f64,
                now,
            ) {
                self.folder_identity.clear();
                self.folder_selected = None;
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if !self.motion.pressed() {
            return;
        }
        let now = cx.background_executor().now();
        if e.pressed_button != Some(MouseButton::Left) {
            self.cancel_pointer(w, cx);
            return;
        }
        if self
            .motion
            .update_swipe(SwipeSource::Pointer, f32::from(e.position.x) as f64, now)
        {
            self.selected.clear();
            self.nav.selected = None;
            cx.stop_propagation();
            cx.notify();
        }
    }
    fn cancel_pointer(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.folder_pages.pressed() {
            self.folder_pages
                .cancel_swipe(cx.background_executor().now());
            self.folder_page = self.folder_pages.page().unwrap_or(0);
            self.folder_identity.clear();
            self.folder_selected = None;
            cx.notify();
            return;
        }
        if !self.motion.pressed() {
            return;
        }
        self.motion.cancel_swipe(cx.background_executor().now());
        let total = self.session.borrow().rows().len();
        self.nav.set_page(
            self.motion.page().unwrap_or(0),
            total,
            self.metrics(w).page_count.max(1) as usize,
        );
        self.selected.clear();
        cx.notify();
    }
    fn pointer_up(&mut self, e: &gpui::MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.folder_pages.pressed() {
            let outcome = self.folder_pages.end_swipe(
                SwipeSource::Pointer,
                f32::from(e.position.x) as f64,
                cx.background_executor().now(),
            );
            if let SwipeEnd::Settled { page } = outcome {
                self.folder_page = page;
                self.folder_identity.clear();
                self.folder_selected = None;
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if !self.motion.pressed() {
            return;
        }
        let now = cx.background_executor().now();
        let outcome =
            self.motion
                .end_swipe(SwipeSource::Pointer, f32::from(e.position.x) as f64, now);
        cx.stop_propagation();
        match outcome {
            SwipeEnd::Settled { page } => {
                let total = self.session.borrow().rows().len();
                self.nav
                    .set_page(page, total, self.metrics(w).page_count.max(1) as usize);
                self.selected.clear();
                cx.notify();
            }
            SwipeEnd::Click => {
                let fullscreen_normal = {
                    let s = self.session.borrow();
                    s.kind == Variant::FullScreen && !s.preview && s.launching.is_none()
                };
                if fullscreen_normal && self.background_hit(e.position, w, now) {
                    self.store_home();
                    w.remove_window();
                }
            }
            SwipeEnd::Ignored => {}
        }
    }
    fn folder_geometry(&self, m: &Metrics, count: usize, w: &Window, cx: &App) -> FolderGeometry {
        // Same 400-weight family as Toolkit Label. Source TextField baseline
        // is centered line-box ascent; platform font rasterization may differ.
        let mut font = gpui::Font::default();
        let family = &Theme::current(cx).font_family;
        if !family.is_empty() {
            font.family = family.clone().into();
        }
        let text = w.text_system();
        let id = text.resolve_font(&font);
        let size = px(folder::name_font(m) as f32);
        let a = f32::from(text.ascent(id, size)) as f64;
        let d = f32::from(text.descent(id, size)).abs() as f64;
        FolderGeometry::new(m, count, (folder::name_height(m) - a - d) / 2. + a)
    }
    fn open_folder(&mut self, id: &str, now: Instant) {
        let from = self
            .painted_cells
            .iter()
            .find(|c| c.folder.is_none() && c.id == id)
            .map(|c| c.icon);
        self.folder = Some(id.to_owned());
        self.closing_folder = None;
        self.folder_motion.open(from, now);
        self.folder_indicator.reset();
        self.indicator_owner = None;
        self.cell_springs.clear();
        self.pending_cell_moves.clear();
        self.folder_pages = PageMotion::new(0., 0);
        self.folder_page = 0;
        self.folder_selected = None;
        self.folder_identity.clear();
    }
    fn clear_folder(&mut self) {
        self.folder = None;
        self.closing_folder = None;
        self.folder_motion.reset();
        self.folder_indicator.reset();
        self.indicator_owner = None;
        self.cell_springs.clear();
        self.pending_cell_moves.clear();
        self.folder_pages = PageMotion::new(0., 0);
        self.folder_identity.clear();
        self.folder_selected = None;
        self.rename = None;
        self.rename_sub = None;
    }
    fn dismiss_folder(&mut self, now: Instant) {
        if let Some(id) = self.folder.take() {
            self.closing_folder = Some(id);
            self.indicator_owner = None;
            self.folder_motion.dismiss(now);
            self.folder_pages.finish(now);
            self.folder_identity.clear();
            self.folder_selected = None;
            self.rename = None;
            self.rename_sub = None;
        }
    }
    fn sync_folder_pages(&mut self, g: &FolderGeometry, now: Instant) {
        self.folder_page = self.folder_page.min(g.pages - 1);
        self.folder_pages.set_layout(g.panel.w, g.pages, now);
        if !self.folder_pages.swiping() && self.folder_pages.page() != Some(self.folder_page) {
            self.folder_pages.jump_to_page(self.folder_page, now);
        }
    }
    fn indicator_press(
        &mut self,
        owner: IndicatorOwner,
        p: Point<Pixels>,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.indicator_owner.is_some()
            || self.drag.is_some()
            || self.motion.pressed()
            || self.folder_pages.pressed()
            || self.menu.is_some()
            || self.closing_folder.is_some()
        {
            return;
        }
        let g = match &owner {
            IndicatorOwner::Root if self.folder.is_none() => self.painted_root_indicator,
            IndicatorOwner::Folder(id) if self.folder.as_deref() == Some(id) => {
                self.painted_folder_indicator
            }
            _ => None,
        };
        let Some(g) = g.filter(|g| g.count > 1) else {
            return;
        };
        let (x, y) = (f32::from(p.x) as f64, f32::from(p.y) as f64);
        if !g.bounds.contains(x, y) {
            return;
        }
        self.indicator_owner = Some(owner);
        self.indicator_pick(p, w, cx);
        cx.stop_propagation();
        cx.notify();
    }
    fn indicator_pick(&mut self, p: Point<Pixels>, w: &Window, cx: &mut Context<Self>) {
        let Some(owner) = self.indicator_owner.as_ref() else {
            return;
        };
        if self.painted_extent != (self.metrics(w).width, self.metrics(w).height) {
            self.indicator_owner = None;
            return;
        }
        let g = match owner {
            IndicatorOwner::Root if self.folder.is_none() => self.painted_root_indicator,
            IndicatorOwner::Folder(id) if self.folder.as_deref() == Some(id) => {
                self.painted_folder_indicator
            }
            _ => None,
        };
        let Some(g) = g.filter(|g| g.count > 1) else {
            self.indicator_owner = None;
            return;
        };
        let Some(page) = g.pick(f32::from(p.x) as f64) else {
            return;
        };
        match owner {
            IndicatorOwner::Root => {
                if page != self.nav.page {
                    self.turn_page(page, w, cx)
                }
            }
            IndicatorOwner::Folder(_) => {
                if page != self.folder_page {
                    self.folder_turn(page, w, cx)
                }
            }
        }
    }
    /// Semantic page activation never synthesizes a press/move/release,
    /// never issues an activation token, and cannot steal a physical gesture.
    fn semantic_indicator_pick(
        &mut self,
        owner: IndicatorOwner,
        page: usize,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.indicator_owner.is_some()
            || self.drag.is_some()
            || self.motion.pressed()
            || self.folder_pages.pressed()
            || self.menu.is_some()
            || self.closing_folder.is_some()
            || self.rename.is_some()
        {
            return;
        }
        let m = self.metrics(w);
        if self.painted_extent != (m.width, m.height) {
            return;
        }
        let g = match &owner {
            IndicatorOwner::Root if self.folder.is_none() => self.painted_root_indicator,
            IndicatorOwner::Folder(id) if self.folder.as_deref() == Some(id) => {
                self.painted_folder_indicator
            }
            _ => None,
        };
        let Some(g) = g.filter(|g| g.count > 1 && page < g.count) else {
            return;
        };
        let dot = g.dot_rect(page);
        // Reject stale/fully clipped accessibility targets just as the
        // actual currently painted indicator excludes them.
        if dot.right() <= 0.
            || dot.x >= m.width as f64
            || dot.bottom() <= 0.
            || dot.y >= m.height as f64
        {
            return;
        }
        match owner {
            IndicatorOwner::Root => {
                if page != self.nav.page {
                    self.turn_page(page, w, cx)
                }
            }
            IndicatorOwner::Folder(_) => {
                if page != self.folder_page {
                    self.folder_turn(page, w, cx)
                }
            }
        }
    }
    fn indicator_element(
        &self,
        g: IndicatorGeometry,
        state: &Indicator,
        owner: IndicatorOwner,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kind = self.session.borrow().kind;
        let folder = matches!(owner, IndicatorOwner::Folder(_));
        let ink = if kind == Variant::Classic && !folder {
            Rgba::from(Theme::current(cx).text)
        } else {
            gpui::rgb(0xffffff)
        };
        let mut el = place_box(div(), g.bounds)
            .id(if folder {
                "folder-indicator"
            } else {
                "root-indicator"
            })
            .opacity(state.opacity() as f32);
        let active = g.count > 1
            && self.closing_folder.is_none()
            && match &owner {
                IndicatorOwner::Root => self.folder.is_none(),
                IndicatorOwner::Folder(id) => self.folder.as_deref() == Some(id),
            };
        if active {
            let pointer_owner = owner.clone();
            el = el.occlude().cursor_pointer().on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, e: &gpui::MouseDownEvent, w, cx| {
                    v.indicator_press(pointer_owner.clone(), e.position, w, cx)
                }),
            );
        }
        let viewport = f32::from(w.viewport_size().width) as f64;
        let viewport_h = f32::from(w.viewport_size().height) as f64;
        let current = if folder {
            self.folder_page
        } else {
            self.nav.page
        };
        for i in g.visible(0., viewport) {
            let r = g.dot_rect(i);
            if r.right() <= 0. || r.x >= viewport || r.bottom() <= 0. || r.y >= viewport_h {
                continue;
            }
            let local = BoxF::new(r.x - g.bounds.x, r.y - g.bounds.y, r.w, r.h);
            let dot = place_box(div(), local)
                .rounded(px(g.dot as f32 / 2.))
                .bg(Rgba {
                    a: state.alpha(i) as f32,
                    ..ink
                });
            if active {
                let weak = cx.weak_entity();
                let action_owner = owner.clone();
                // AccessKit Click is a semantic operation directly on the
                // current page; unlike on_click it does not create an extra
                // physical pointer handler. Source keyboard arrows/Enter and
                // Tab focus order remain unchanged.
                el = el.child(
                    dot.id((if folder { "folder-page" } else { "page" }, i))
                        .role(Role::Button)
                        .aria_label(format!("{} {}", tr("Page"), i + 1))
                        .aria_selected(i == current)
                        .aria_position_in_set(i + 1)
                        .aria_size_of_set(g.count)
                        .on_a11y_action(gpui::AccessibleAction::Click, move |_, w, cx| {
                            let _ = weak.update(cx, |v, cx| {
                                v.semantic_indicator_pick(action_owner.clone(), i, w, cx)
                            });
                        }),
                );
            } else {
                el = el.child(dot);
            }
        }
        el.into_any_element()
    }
    fn folder_turn(&mut self, page: usize, w: &Window, cx: &mut Context<Self>) {
        let Some(id) = self.folder.clone() else {
            return;
        };
        let Some(row) = self.session.borrow().model.row(&id) else {
            return;
        };
        let g = self.folder_geometry(&self.metrics(w), row.children.len(), w, cx);
        let now = cx.background_executor().now();
        self.sync_folder_pages(&g, now);
        if self.folder_pages.go_to_page(page, now) {
            self.folder_page = self.folder_pages.page().unwrap_or(0);
            self.folder_identity.clear();
            self.folder_selected = None;
            cx.notify();
        }
    }
    // TODO: Never discard a committed search update during a drag; use a
    // shared normalization rule for the model and navigation.
    fn apply_query(&mut self, value: &str, now: Instant) {
        if self.drag.is_some() {
            return;
        }
        self.clear_folder();
        self.rename = None;
        self.rename_sub = None;
        self.menu = None;
        let origin_all = self.session.borrow().model.category() == ALL;
        self.session.borrow_mut().model.set_query(value);
        let rows = self.session.borrow().rows();
        self.nav
            .query(!value.trim().is_empty(), rows.len(), origin_all);
        self.selected.capture(&rows, self.nav.selected);
        self.motion.finish(now);
        self.motion.jump_to_page(self.nav.page, now);
        self.folder_identity.clear();
    }
    fn flush_query(&mut self, cx: &App) {
        self.search_task = None;
        let value = self.search.read(cx).value().to_string();
        if self.session.borrow().model.query() != value.trim() {
            self.apply_query(&value, cx.background_executor().now());
        }
    }
    // TODO: Preserve selection/page on the same category, including search clear.
    fn select_category(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        let was_all = self.session.borrow().model.category() == ALL;
        self.session.borrow_mut().model.select_category(id);
        self.nav.category(was_all, id == ALL);
        let now = cx.background_executor().now();
        self.motion.finish(now);
        self.motion.jump_to_page(self.nav.page, now);
        self.selected.clear();
        self.clear_folder();
        self.menu = None;
        self.search_task = None;
        self.search.update(cx, |f, cx| f.set_value("", w, cx));
        w.focus(&self.focus, cx);
        cx.notify();
    }
    fn activate(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.closing_folder.is_some() || self.drag.is_some() || self.folder_pages.pressed() {
            return;
        }
        self.menu = None;
        if self
            .session
            .borrow()
            .model
            .row(id)
            .is_some_and(|r| r.is_folder())
        {
            self.open_folder(id, cx.background_executor().now());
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
        let invalid = self.drag.as_ref().is_some_and(|d| {
            self.session.borrow().model.row(&d.id).is_none()
                || self.session.borrow().model.filtered()
        });
        if invalid {
            self.finish_drag(false, cx);
        }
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
                let (_, fcap) = folder::capacity(&m, row.children.len());
                self.folder_page = self
                    .folder_page
                    .min(pages_for(row.children.len(), fcap).saturating_sub(1));
                self.folder_selected =
                    self.folder_identity
                        .resolve(&row.children, self.folder_page, fcap);
            } else {
                self.clear_folder();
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
                self.clear_folder();
                self.folder_identity = StableSelection::Invalidated;
                cx.notify();
                return;
            };
            let (_, cap) = folder::capacity(&m, row.children.len());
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
    fn commit_rename_now(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.rename.take() {
            let id = draft.folder;
            let value = draft.state.read(cx).value().to_string();
            self.rename_sub = None;
            self.session.borrow_mut().edit(|m| {
                m.rename_folder(&id, &value);
            });
        }
    }
    fn rename(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.session.borrow().model.row(id) else {
            return;
        };
        let font = px(folder::name_font(&self.metrics(w)) as f32);
        let field = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(row.name)
                .validate(|s, _| s.chars().count() <= 64)
        });
        let frame = cx.new(|cx| FieldFrame::input(&field, tr("Folder name"), cx).font_size(font));
        let id = id.to_owned();
        let sub = cx.subscribe_in(&field, w, |v, field, e: &InputEvent, w, cx| {
            let Some(draft) = &v.rename else { return };
            if draft.state.entity_id() != field.entity_id() {
                return;
            }
            let accepted =
                matches!(e, InputEvent::PressEnter { .. }) && !field.read(cx).is_composing();
            let blurred =
                matches!(e, InputEvent::Blur) && draft.frame.read(cx).context_menu(cx).is_none();
            if accepted || blurred {
                v.commit_rename_now(cx);
                w.focus(&v.focus, cx);
                cx.notify();
            }
        });
        if self.folder.as_deref() != Some(&id) {
            self.open_folder(&id, cx.background_executor().now());
        }
        self.rename = Some(RenameDraft {
            folder: id,
            state: field.clone(),
            frame,
        });
        self.rename_sub = Some(sub);
        w.focus(&field.read(cx).focus_handle(cx), cx);
        cx.notify();
    }
    // TODO: Restore the nested source Move to Folder menu with visible keyboard
    // selection, exact current destinations and pulse only after a committed move.
    // TODO(native): Dock pin/remove must go through the actual Dock owner API.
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
                self.clear_folder();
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
        if self.indicator_owner.is_some()
            || self.motion.pressed()
            || self.folder_pages.pressed()
            || self.closing_folder.is_some()
            || self.drag.is_some()
        {
            return;
        }
        self.menu = Some(Menu { target, position });
        self.menu_index = 0;
        cx.notify();
    }
    fn key(&mut self, e: &gpui::KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let key = k.key.as_str();
        // A background press owns its release. A concurrent keyboard input
        // must not create a child popup, change the selected row or steal it.
        // Escape still dismisses/cancels the whole current view.
        if self.drag.is_some() {
            if key == "escape" {
                self.cancel_drag(w, cx);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.closing_folder.is_some() {
            cx.stop_propagation();
            return;
        }
        if (self.indicator_owner.is_some() || self.motion.pressed() || self.folder_pages.pressed())
            && key != "escape"
        {
            cx.stop_propagation();
            return;
        }
        // A composition is owned by the native text input. Do not dismiss the
        // launcher, navigate items or launch a result on an IME commit key.
        if self.search.read(cx).is_composing()
            || self
                .rename
                .as_ref()
                .is_some_and(|draft| draft.state.read(cx).is_composing())
        {
            return;
        }
        if key == "escape" {
            self.indicator_owner = None;
            if self.menu.take().is_some() {
            } else if self.rename.take().is_some() {
                self.rename_sub = None;
                self.dismiss_folder(cx.background_executor().now());
                w.focus(&self.focus, cx);
            } else if self.folder.is_some() {
                self.dismiss_folder(cx.background_executor().now());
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
                    let (cols, cap) = folder::capacity(&metrics, f.children.len());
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
                        let now = cx.background_executor().now();
                        self.folder_pages.go_to_page(self.folder_page, now);
                        self.folder_identity.capture(&f.children, Some(i));
                    }
                }
            } else {
                let rows = self.session.borrow().rows();
                let cap = metrics.page_count.max(1) as usize;
                let now = cx.background_executor().now();
                self.sync_motion(&metrics, rows.len(), now);
                self.nav.selected = self.selected.resolve(&rows, self.nav.page, cap);
                self.nav
                    .arrow(dir, rows.len(), metrics.columns as usize, cap);
                if self.motion.page() != Some(self.nav.page) {
                    self.motion.go_to_page(self.nav.page, now);
                }
                self.selected.capture(&rows, self.nav.selected);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if matches!(key, "enter" | "return" | "numpadenter" | "keypadenter") {
            // Focused editor submits through its PressEnter event; there must
            // never be a second activation from the launcher's capture handler.
            if search_focused && key == "enter" {
                return;
            }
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
                let value = format!("{}{text}", self.search.read(cx).value());
                self.search.update(cx, |f, cx| f.replace_all(value, w, cx));
                w.focus(&self.search.read(cx).focus_handle(cx), cx);
                cx.stop_propagation();
                cx.notify();
            }
        }
    }
    fn wheel(&mut self, e: &gpui::ScrollEvent, w: &Window, cx: &mut Context<Self>) {
        if self.indicator_owner.is_some()
            || self.motion.pressed()
            || self.folder_pages.pressed()
            || self.closing_folder.is_some()
            || self.drag.is_some()
        {
            cx.stop_propagation();
            return;
        }
        let now = cx.background_executor().now();
        let m = self.metrics(w);
        // GPUI Wayland maps raw value120 to NEGATIVE 3 lines/notch. Recover
        // exact notch units. Continuous logical pixels/pages use the nearest
        // available normalized units; physical touch samples remain native work.
        let (x, y) = match e.delta {
            gpui::ScrollDelta::Lines(p) => (-40.0 * p.x as f64, -40.0 * p.y as f64),
            gpui::ScrollDelta::Pixels(p) => (-f32::from(p.x) as f64, -f32::from(p.y) as f64),
            gpui::ScrollDelta::Pages(p) => (-120.0 * p.x as f64, -120.0 * p.y as f64),
        };
        if let Some(id) = self.folder.clone() {
            let row = self.session.borrow().model.row(&id);
            if let Some(row) = row {
                let g = self.folder_geometry(&m, row.children.len(), w, cx);
                self.sync_folder_pages(&g, now);
                if self.folder_pages.wheel(x, y, now) {
                    self.folder_page = self.folder_pages.page().unwrap_or(0);
                    self.folder_selected = None;
                    self.folder_identity.clear();
                    cx.notify();
                }
            }
            cx.stop_propagation();
            return;
        }
        if self.menu.is_some() {
            return;
        }
        let total = self.session.borrow().rows().len();
        self.sync_motion(&m, total, now);
        if self.motion.wheel(x, y, now) {
            self.nav.set_page(
                self.motion.page().unwrap_or(0),
                total,
                m.page_count.max(1) as usize,
            );
            self.selected.clear();
            cx.notify();
        }
        if x != 0.0 || y != 0.0 {
            cx.stop_propagation();
        }
    }
    // TODO: Reject structural drag while the committed editor already contains
    // a search query, even before the debounce; restore source icon-only threshold.
    fn start_drag(
        &mut self,
        item: &DragItem,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        if item.generation != self.generation
            || self.drag.is_some()
            || self.motion.pressed()
            || self.folder_pages.pressed()
            || self.closing_folder.is_some()
            || self.menu.is_some()
            || self.rename.is_some()
        {
            return None;
        }
        if !self
            .session
            .borrow_mut()
            .begin_drag(self.generation, &item.id)
        {
            return None;
        }
        self.drag_serial = self.drag_serial.wrapping_add(1);
        let serial = self.drag_serial;
        self.drag = Some(LiveDrag {
            id: item.id.clone(),
            serial,
            timing: DragTiming::default(),
            position,
        });
        self.selected.clear();
        self.folder_identity.clear();
        self.folder_selected = None;
        cx.notify();
        Some(serial)
    }
    fn finish_drag(&mut self, keep: bool, cx: &mut Context<Self>) {
        if self.drag.take().is_none() {
            return;
        }
        self.drag_task = None;
        self.session.borrow_mut().finish_drag(self.generation, keep);
        if !keep {
            self.cell_springs.clear();
            self.pending_cell_moves.clear();
        }
        self.menu = None;
        cx.notify();
    }
    fn cancel_drag(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.drag.is_some() {
            self.finish_drag(false, cx);
            cx.stop_active_drag(w);
            self.reconcile_after_model_change(w, cx);
        }
    }
    // TODO: Use the original variant-specific FullScreen edge-paging geometry.
    fn drag_target(&self, id: &str, position: Point<Pixels>, m: &Metrics) -> DropTarget {
        if self.painted_extent != (m.width, m.height) {
            return DropTarget::Outside;
        }
        let x = f32::from(position.x) as f64;
        let y = f32::from(position.y) as f64;
        if x < 0. || y < 0. || x >= m.width as f64 || y >= m.height as f64 {
            return DropTarget::Outside;
        }
        let s = self.session.borrow();
        if s.model.filtered() || s.model.row(id).is_none() {
            return DropTarget::Outside;
        }
        if let Some(folder) = self.folder.as_deref() {
            let Some(panel) = self.painted_folder_panel else {
                return DropTarget::Outside;
            };
            if !panel.contains(x, y) {
                return DropTarget::Outside;
            }
            let scale =
                panel.w / (m.columns.clamp(1, 4) * m.cell_width + 2 * m.cell_spacing) as f64;
            let side = (m.cell_spacing as f64 + (m.cell_width - m.icon_size) as f64 / 2.) * scale;
            let page = self.folder_page;
            let pages = self.folder_pages.total_pages();
            if x < panel.x + side && page > 0 {
                return DropTarget::Edge(-1);
            }
            if x >= panel.right() - side && page + 1 < pages {
                return DropTarget::Edge(1);
            }
            return self
                .painted_cells
                .iter()
                .rev()
                .find(|c| {
                    c.folder.as_deref() == Some(folder)
                        && c.slot.contains(x, y)
                        && c.id != id
                        && s.model.folder_of(&c.id) == Some(folder)
                })
                .map_or(DropTarget::Empty, |c| DropTarget::Reorder(c.id.clone()));
        }
        let left = m.grid_area.x as f64;
        let right = m.grid_area.right() as f64;
        let page = self.nav.page;
        let pages = pages_for(s.rows().len(), m.page_count.max(1) as usize);
        if pages > 1 {
            if x >= left - m.outer_margin_h as f64 && x < left + 7. {
                return if page > 0 {
                    DropTarget::Edge(-1)
                } else {
                    DropTarget::Empty
                };
            }
            if x >= right - 7. && x <= right + m.outer_margin_h as f64 {
                return if page + 1 < pages {
                    DropTarget::Edge(1)
                } else {
                    DropTarget::Empty
                };
            }
        }
        if !point_in(m.grid_area, x, y) {
            return DropTarget::Outside;
        }
        let Some(c) = self.painted_cells.iter().rev().find(|c| {
            c.folder.is_none()
                && c.slot.contains(x, y)
                && c.id != id
                && s.model.row(&c.id).is_some()
                && s.model.folder_of(&c.id).is_none()
        }) else {
            return DropTarget::Empty;
        };
        if s.model.app(id).is_some() && c.icon.contains(x, y) {
            DropTarget::Merge(c.id.clone())
        } else {
            DropTarget::Reorder(c.id.clone())
        }
    }
    fn update_drag(
        &mut self,
        item: &DragItem,
        position: Point<Pixels>,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .drag
            .as_ref()
            .is_some_and(|d| d.id == item.id && item.generation == self.generation)
        {
            return;
        }
        let m = self.metrics(w);
        if self.painted_extent != (m.width, m.height) {
            self.leave_drag_target(w, cx);
            return;
        }
        if let Some(folder) = self.folder.clone() {
            let (x, y) = (f32::from(position.x) as f64, f32::from(position.y) as f64);
            if self
                .painted_folder_panel
                .is_some_and(|panel| !panel.contains(x, y))
            {
                let detached = {
                    let mut s = self.session.borrow_mut();
                    s.model.folder_of(&item.id) == Some(folder.as_str())
                        && s.model.remove_from_folder(&item.id)
                };
                if detached {
                    self.clear_folder();
                    self.drag.as_mut().unwrap().timing.clear();
                }
            }
        }
        let target = self.drag_target(&item.id, position, &m);
        let d = self.drag.as_mut().unwrap();
        d.position = position;
        if d.timing.update(target, cx.background_executor().now()) {
            self.arm_drag_timer(w, cx);
            cx.notify();
        }
    }
    fn leave_drag_target(&mut self, w: &Window, cx: &mut Context<Self>) {
        self.indicator_owner = None;
        // The platform can send MouseExited without a final move. Do not
        // let a stationary edge/hover timer mutate the model after leaving.
        if let Some(d) = self.drag.as_mut() {
            d.timing.clear();
            self.drag_task = None;
            cx.notify();
        }
        self.cancel_pointer(w, cx);
    }
    fn arm_drag_timer(&mut self, w: &Window, cx: &mut Context<Self>) {
        self.drag_task = None;
        let Some((serial, deadline)) = self
            .drag
            .as_ref()
            .and_then(|d| d.timing.deadline().map(|deadline| (d.serial, deadline)))
        else {
            return;
        };
        let delay = deadline.saturating_duration_since(cx.background_executor().now());
        self.drag_task = Some(cx.spawn_in(w, async move |weak, cx| {
            cx.background_executor().timer(delay).await;
            let _ = weak.update_in(cx, |v, w, cx| v.drag_timeout(serial, w, cx));
        }));
    }
    fn reorder_to(&mut self, id: &str, target: &str) -> bool {
        let mut s = self.session.borrow_mut();
        let rows = if let Some(folder) = s.model.folder_of(id) {
            let Some(f) = s.model.row(folder) else {
                return false;
            };
            f.children
        } else {
            s.rows()
        };
        let Some(from) = rows.iter().position(|r| r.id == id) else {
            return false;
        };
        let Some(to) = rows.iter().position(|r| r.id == target) else {
            return false;
        };
        if from == to {
            return false;
        }
        // Source Model::move uses destination index (after removal), not
        // insert-before the original target when moving forwards.
        let before = if from < to {
            rows.get(to + 1)
        } else {
            rows.get(to)
        }
        .map(|r| r.id.as_str());
        let changed = s.model.reorder(id, before);
        drop(s);
        if changed {
            self.pending_cell_moves = self
                .painted_cells
                .iter()
                .map(|c| ((c.folder.clone(), c.id.clone()), (c.slot, c.base_slot)))
                .collect();
        }
        changed
    }
    fn cell_offset(
        &mut self,
        id: &str,
        parent: Option<&str>,
        base: BoxF,
        now: Instant,
    ) -> (f64, f64) {
        let key = (parent.map(str::to_owned), id.to_owned());
        if let Some((old, old_base)) = self.pending_cell_moves.remove(&key) {
            // Incompatible zoom/resize does not animate a stale physical slot.
            if (old.w - base.w).abs() < 0.01
                && (old.h - base.h).abs() < 0.01
                && (old_base.x != base.x || old_base.y != base.y)
            {
                let dx = old.x - base.x;
                let dy = old.y - base.y;
                if let Some(spring) = self.cell_springs.get_mut(&key) {
                    spring.retarget(dx, dy, now);
                } else if dx != 0. || dy != 0. {
                    self.cell_springs
                        .insert(key.clone(), SlotSpring::new(dx, dy, now));
                }
            }
        }
        if let Some(spring) = self.cell_springs.get_mut(&key) {
            let pos = spring.sample(now);
            if spring.running() {
                return pos;
            }
            self.cell_springs.remove(&key);
        }
        (0., 0.)
    }
    fn drag_timeout(&mut self, serial: u64, w: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.drag.as_ref().filter(|d| d.serial == serial) else {
            return;
        };
        let id = d.id.clone();
        let position = d.position;
        if !cx.has_active_drag() {
            self.cancel_drag(w, cx);
            return;
        }
        let current = self.drag_target(&id, position, &self.metrics(w));
        let now = cx.background_executor().now();
        let d = self.drag.as_mut().unwrap();
        if d.timing.update(current, now) {
            self.arm_drag_timer(w, cx);
            cx.notify();
            return;
        }
        let settling = self.motion.settling(now) || self.folder_pages.settling(now);
        let action = d.timing.tick(now, settling);
        match action {
            Some(TimedAction::Reorder(target)) => {
                if self.reorder_to(&id, &target) {
                    if self.folder.is_some() {
                        self.folder_pages.mark_reorder(now)
                    } else {
                        self.motion.mark_reorder(now)
                    }
                    self.reconcile_after_model_change(w, cx);
                }
            }
            Some(TimedAction::Page(side)) => {
                if self.folder.is_some() {
                    let page = self.folder_page.saturating_add_signed(side as isize);
                    self.folder_turn(page, w, cx);
                } else {
                    let page = self.nav.page.saturating_add_signed(side as isize);
                    self.turn_page(page, w, cx);
                }
            }
            None => {}
        }
        self.arm_drag_timer(w, cx);
        cx.notify();
    }
    fn drop_active(&mut self, item: &DragItem, w: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self
            .drag
            .as_ref()
            .filter(|d| d.id == item.id && item.generation == self.generation)
        else {
            return;
        };
        let id = d.id.clone();
        self.update_drag(item, w.mouse_position(), w, cx);
        let target = self.drag_target(&id, w.mouse_position(), &self.metrics(w));
        let keep = target != DropTarget::Outside;
        let changed = match target {
            DropTarget::Merge(target) => {
                let merged = {
                    let mut s = self.session.borrow_mut();
                    let created = s.model.row(&target).is_some_and(|r| !r.is_folder());
                    let label = s.model.new_folder_name(&tr("New Folder"));
                    s.model
                        .merge_named(&id, &target, &label)
                        .and_then(|folder| {
                            let count = s.model.row(&folder)?.children.len();
                            Some((
                                folder,
                                if created {
                                    MergeAnimation::Created
                                } else {
                                    MergeAnimation::Added(count.saturating_sub(1))
                                },
                            ))
                        })
                };
                if let Some((folder, kind)) = merged {
                    self.folder_pulses.insert(
                        folder,
                        FolderPulse::new(kind, cx.background_executor().now()),
                    );
                    true
                } else {
                    false
                }
            }
            DropTarget::Reorder(target) => {
                // Original drop applies a pending hover only. A completed
                // timed reorder must not be applied a second time.
                if self
                    .drag
                    .as_ref()
                    .is_some_and(|d| d.timing.deadline().is_some())
                {
                    self.reorder_to(&id, &target)
                } else {
                    false
                }
            }
            _ => false,
        };
        if changed {
            let now = cx.background_executor().now();
            if self.folder.is_some() {
                self.folder_pages.mark_reorder(now)
            } else {
                self.motion.mark_reorder(now)
            }
        }
        self.finish_drag(keep, cx);
        cx.stop_propagation();
        self.reconcile_after_model_change(w, cx);
    }
}
fn point_in(r: Rect, x: f64, y: f64) -> bool {
    x >= r.x as f64 && x < r.right() as f64 && y >= r.y as f64 && y < r.bottom() as f64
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
fn place_box(d: gpui::Div, r: BoxF) -> gpui::Div {
    d.absolute()
        .left(px(r.x as f32))
        .top(px(r.y as f32))
        .w(px(r.w.max(0.) as f32))
        .h(px(r.h.max(0.) as f32))
}
fn scaled_metrics(m: &Metrics, scale: f64) -> Metrics {
    let mut n = m.clone();
    let sz = |v: i32| ((v as f64 * scale).round() as i32).max(1);
    n.icon_size = sz(m.icon_size);
    n.selection_width = sz(m.selection_width);
    n.label_pixel_size = sz(m.label_pixel_size);
    n.label_line_height = sz(m.label_line_height);
    n.cell_padding_v = (m.cell_padding_v as f64 * scale).round() as i32;
    n.cell_spacing = sz(m.cell_spacing);
    n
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
/// Classic's original EmptyFavorites widget, centered in the grid rather
/// than the whole window. Both lines wrap at the source's measured width;
/// a short grid omits the decorative star without removing the guidance.
fn empty_favorites(grid: Rect, w: &Window, cx: &App) -> gpui::Div {
    let mut title = Label::new(tr("No favorites yet"));
    title.set_font_size(16.);
    title.set_weight(600);
    title.set_wrap(true);
    title.set_text_alignment(TextAlignment::Center);
    let mut hint = Label::new(tr("Right-click an app and choose “Add to Favorites”."));
    hint.set_font_size(13.);
    hint.set_wrap(true);
    hint.set_text_alignment(TextAlignment::Center);

    let width = (grid.w - 16).clamp(1, 340);
    let title_height = title.height_for_width(f64::from(width), w, cx).ceil() as i32;
    let hint_height = hint.height_for_width(f64::from(width), w, cx).ceil() as i32;
    let show_star = grid.h >= title_height + hint_height + 60;
    let height = if show_star { 39 } else { 0 } + title_height + 5 + hint_height;
    let x = (f64::from(grid.w - width) / 2.).round() as i32;
    let mut y = ((f64::from(grid.h - height) / 2.).round() as i32).max(0);
    let mut body = place(div(), grid).overflow_hidden();
    if show_star {
        let icon_x = (f64::from(grid.w - 28) / 2.).round() as i32;
        body = body.child(
            place(div(), Rect::new(icon_x, y, 28, 28))
                .debug_selector(|| "empty-favorites-star".into())
                .opacity(0.6)
                .child(Icon::new(glyph_name(FAVORITE_GLYPH), 28.).element(cx)),
        );
        y += 39;
    }
    body.child(
        place(title.element(w, cx), Rect::new(x, y, width, title_height))
            .debug_selector(|| "empty-favorites-title".into()),
    )
    .child(
        place(
            hint.element(w, cx),
            Rect::new(x, y + title_height + 5, width, hint_height),
        )
        .debug_selector(|| "empty-favorites-hint".into())
        .opacity(0.78),
    )
}
fn app_icon(row: &Row, icon_size: i32, w: &Window, cx: &App) -> AnyElement {
    let theme = Theme::current(cx);
    let scale = w.scale_factor();
    let primary = theme_icon_resolution(&theme.icon_theme, &row.icon, icon_size, f64::from(scale));
    let fallback = theme_icon_resolution(
        &theme.icon_theme,
        "application-x-executable",
        icon_size,
        f64::from(scale),
    )
    .or_else(|| {
        theme_icon_resolution(
            "hicolor",
            "application-x-executable",
            icon_size,
            f64::from(scale),
        )
    });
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
        let title = category_label(id);
        // Keyboard focus belongs to the launcher/search, not each category.
        // Preserve that ownership while exposing a named semantic button.
        let el = Button::new(format!("category-{id}"))
            // TODO: Restore source category keyboard focus and arrow navigation.
            .focusable(false)
            .accessibility_label(title.clone())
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
            .justify_start()
            .child(Icon::new(icon, 20.).element(cx))
            .child(label(title, 13, if selected { 600 } else { 400 }, w, cx).flex_1())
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
        draw_offset: (f64, f64),
        _screen_offset_x: f64,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::current(cx).clone();
        let icon = if row.is_folder() {
            let frame = self
                .painted_previews
                .get(&row.id)
                .copied()
                .unwrap_or(PreviewFrame {
                    scale: 1.,
                    added: None,
                    finished: true,
                });
            let size = m.icon_size as f64 * frame.scale;
            let offset = (m.icon_size as f64 - size) / 2.;
            let mut plate = place_box(div(), BoxF::new(offset, offset, size, size))
                .rounded(px((size * 0.22 + 0.5).floor() as f32))
                .bg(gpui::rgba(0xffffff38));
            for (i, child) in row
                .children
                .iter()
                .take(cell_motion::PREVIEW_LIMIT)
                .enumerate()
            {
                if let Some(base) = cell_motion::preview_slot(m.icon_size as f64, i) {
                    let r = BoxF::new(
                        base.x * frame.scale,
                        base.y * frame.scale,
                        base.w * frame.scale,
                        base.h * frame.scale,
                    );
                    let alpha = frame.added.filter(|(n, _)| *n == i).map_or(1., |(_, t)| t) as f32;
                    plate = plate.child(place_box(div(), r).opacity(alpha).child(app_icon(
                        child,
                        (r.w as i32).max(1),
                        w,
                        cx,
                    )));
                }
            }
            div()
                .relative()
                .size(px(m.icon_size as f32))
                .child(plate)
                .into_any_element()
        } else {
            app_icon(row, m.icon_size, w, cx)
        };
        let mut text = Label::new(row.name.clone());
        text.set_font_size(m.label_pixel_size as f64);
        text.set_fixed_line_height(m.label_line_height as f64);
        text.set_wrap(true);
        let label_width = (m.selection_width - m.cell_spacing).max(1) as f64;
        let label_height = (m.label_line_height * 2).max(1) as f64;
        let label_y = (m.cell_padding_v.max(0) + m.icon_size + m.cell_spacing) as f64;
        let line = (text.ascent(w, cx) + text.descent(w, cx)).max(1.);
        text.set_maximum_line_count(((label_height / line).floor() as usize).clamp(1, 2));
        text.set_text_alignment(TextAlignment::Center);
        let bg = theme.second_background;
        let ink = if cell_motion::white_ink(bg.r, bg.g, bg.b) {
            Color::rgb(0xffffff)
        } else {
            Color::rgb(0)
        };
        text.set_color(Some(ink.into()));
        let selection_y = (m.cell_padding_v - m.selection_padding).max(0) as f64;
        let selection_h = if selected && self.drag.as_ref().is_none_or(|d| d.id != row.id) {
            (rect.h as f64 - selection_y)
                .min(
                    label_y
                        + text.height_for_width(label_width, w, cx)
                        + (m.icon_size as f64 * 0.14 + 0.5).floor()
                        - selection_y,
                )
                .max(0.)
        } else {
            0.
        };
        // Label::clone intentionally gets a new layout cache; share this
        // exact rendered Label across its element and the mark canvas instead.
        let marker_text = Rc::new(text);
        let id = row.id.clone();
        let menu_id = id.clone();
        let drag = DragItem {
            id: id.clone(),
            label: row.name.clone(),
            generation: self.generation,
        };
        let mut tile = div()
            .absolute()
            .left(px(
                (rect.x as f64 + (rect.w - m.selection_width) as f64 / 2.0 + draw_offset.0) as f32,
            ))
            .top(px((rect.y as f64 + draw_offset.1) as f32))
            .w(px(m.selection_width.max(1) as f32))
            .h(px(rect.h.max(1) as f32))
            .id(format!("app-{}", row.id))
            .role(Role::Button)
            .aria_label(row.name.clone())
            .aria_selected(selected)
            .rounded(px((m.icon_size / 5).max(4) as f32))
            .cursor_pointer()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(m.cell_padding_v.max(0) as f32))
            .gap(px(m.cell_spacing as f32))
            .when(selected, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(0.))
                        .top(px(selection_y as f32))
                        .w(px(m.selection_width as f32))
                        .h(px(selection_h as f32))
                        .rounded(px((m.icon_size as f64 * 0.2 + 0.5).floor() as f32))
                        .bg(Rgba::from(ink.with_alpha(0.2))),
                )
            })
            .child(
                div()
                    .relative()
                    .size(px(m.icon_size as f32))
                    .when(
                        self.drag.as_ref().is_some_and(
                            |d| matches!(d.timing.target(),DropTarget::Merge(id)if id==&row.id),
                        ),
                        |d| {
                            let grow = (m.icon_size as f64 * 0.12 + 0.5).floor() as f32;
                            let side = m.icon_size as f32 + 2. * grow;
                            d.child(
                                div()
                                    .absolute()
                                    .left(px(-grow))
                                    .top(px(-grow))
                                    .size(px(side))
                                    .rounded(px((side * 0.22 + 0.5).floor()))
                                    .bg(Rgba::from(ink.with_alpha(0.25))),
                            )
                        },
                    )
                    .child(icon),
            )
            .child(
                marker_text
                    .element(w, cx)
                    .w(px(label_width as f32))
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
        if row.new_installed
            && !row.name.is_empty()
            && self.drag.as_ref().is_none_or(|d| d.id != row.id)
        {
            let width = m.selection_width as f64;
            let icon_size = m.icon_size as f64;
            let spacing = m.cell_spacing as f64;
            let highlight = Rgba::from(theme.highlight);
            #[cfg(feature = "interaction-tests")]
            let mark_log = self.painted_marks.clone();
            #[cfg(feature = "interaction-tests")]
            let mark_id = row.id.clone();
            tile = tile.child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        // The native Toolkit Label has already completed prepaint.
                        // Read its *painted* first row, not a guessed text width.
                        if let Some(line) = marker_text.line_geometry(0) {
                            let r = cell_motion::mark_rect(
                                width,
                                label_width,
                                label_y,
                                line.width,
                                line.top,
                                line.height,
                                icon_size,
                                spacing,
                            );
                            let origin =
                                bounds.origin + gpui::point(px(r.x as f32), px(r.y as f32));
                            w.paint_quad(gpui::quad(
                                Bounds {
                                    origin,
                                    size: size(px(r.w as f32), px(r.h as f32)),
                                },
                                gpui::Corners::all(px(r.w as f32 / 2.)),
                                highlight,
                                gpui::Edges::all(px(0.)),
                                gpui::transparent_black(),
                                gpui::BorderStyle::default(),
                            ));
                            #[cfg(feature = "interaction-tests")]
                            mark_log.borrow_mut().insert(
                                mark_id,
                                (
                                    r,
                                    BoxF::new(0., line.top, line.width, line.height),
                                    label_width,
                                    marker_text.line_count(),
                                ),
                            );
                        }
                    },
                )
                .absolute()
                .size_full(),
            );
        }
        if let Some(d) = self.drag.as_ref() {
            if d.id == row.id {
                tile = tile.opacity(0.);
            }
        }
        if !self.session.borrow().model.filtered() && self.closing_folder.is_none() {
            let weak = cx.weak_entity();
            tile = tile
                .on_drag(drag, move |item, _, w, cx| {
                    let serial = weak
                        .update(cx, |v, cx| v.start_drag(item, w.mouse_position(), cx))
                        .ok()
                        .flatten();
                    let ending = weak.clone();
                    let label = item.label.clone();
                    if serial.is_some() {
                        let _ =
                            weak.update(cx, |v, cx| v.update_drag(item, w.mouse_position(), w, cx));
                    }
                    cx.new(|cx| DragBadge {
                        label,
                        _release: cx.on_release(move |_, cx| {
                            let _ = ending.update(cx, |v, cx| {
                                if serial.is_some() && v.drag.as_ref().map(|d| d.serial) == serial {
                                    v.finish_drag(false, cx);
                                }
                            });
                        }),
                    })
                })
                .on_drop(cx.listener(|v, item: &DragItem, w, cx| v.drop_active(item, w, cx)));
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
        let g = self.folder_geometry(m, row.children.len(), w, cx);
        let now = cx.background_executor().now();
        self.sync_folder_pages(&g, now);
        self.folder_selected =
            self.folder_identity
                .resolve(&row.children, self.folder_page, g.capacity);
        let panelbox = self.folder_motion.panel(g.panel);
        let scale = (panelbox.w / g.panel.w).max(0.001);
        let progress = self.folder_motion.progress().clamp(0., 1.) as f32;
        let interactive = self.folder.is_some();
        self.painted_folder_panel = Some(panelbox);
        let mut panel = place_box(div(), panelbox)
            .id("folder-panel")
            .occlude()
            .overflow_hidden()
            .rounded(px((m.icon_size as f64 * 0.3).round() as f32 * scale as f32))
            .bg(Rgba::from(theme.second_background));
        // GPUI does not expose general subtree transform on Div. Scale and
        // translate actual cell geometry/label/icon metrics, so input follows
        // painted positions. Pixel-exact transformed glyphs remain native QA.
        let sm = scaled_metrics(m, scale);
        for visible in self.folder_pages.visible_pages(now) {
            let start = visible.page * g.capacity;
            for (i, child) in row.children.iter().skip(start).take(g.capacity).enumerate() {
                let base_slot = g.cell(m, i, visible.x).scaled_in(g.panel, panelbox);
                let (dx, dy) = self.cell_offset(&child.id, Some(id), base_slot, now);
                let slot = BoxF::new(base_slot.x + dx, base_slot.y + dy, base_slot.w, base_slot.h);
                if slot.right() <= panelbox.x || slot.x >= panelbox.right() {
                    continue;
                }
                let icon = BoxF::new(
                    slot.x + (slot.w - sm.icon_size as f64) / 2.,
                    slot.y + sm.cell_padding_v.max(0) as f64,
                    sm.icon_size as f64,
                    sm.icon_size as f64,
                );
                self.painted_cells.push(PaintedCell {
                    id: child.id.clone(),
                    slot,
                    base_slot,
                    icon,
                    folder: Some(id.to_owned()),
                });
                let r = Rect::new(0, 0, slot.w.round() as i32, slot.h.round() as i32);
                panel = panel.child(self.tile(
                    child,
                    r,
                    &sm,
                    self.folder_selected == Some(start + i),
                    (slot.x - panelbox.x, slot.y - panelbox.y),
                    slot.x,
                    w,
                    cx,
                ));
            }
        }
        panel = panel
            .on_scroll(cx.listener(|v, e: &gpui::ScrollEvent, w, cx| v.wheel(e, w, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, e: &gpui::MouseDownEvent, w, cx| v.pointer_down(e, w, cx)),
            )
            .on_mouse_move(
                cx.listener(|v, e: &gpui::MouseMoveEvent, w, cx| v.pointer_move(e, w, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, e: &gpui::MouseUpEvent, w, cx| v.pointer_up(e, w, cx)),
            )
            .on_drop(cx.listener(|v, item: &DragItem, w, cx| v.drop_active(item, w, cx)));
        let mut overlay = div()
            .absolute()
            .size_full()
            .occlude()
            .opacity(progress)
            .on_scroll(cx.listener(|v, e: &gpui::ScrollEvent, w, cx| v.wheel(e, w, cx)))
            .on_mouse_move(
                cx.listener(|v, e: &gpui::MouseMoveEvent, w, cx| v.pointer_move(e, w, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, e: &gpui::MouseUpEvent, w, cx| v.pointer_up(e, w, cx)),
            )
            .child(
                div()
                    .id("folder-dismiss")
                    .absolute()
                    .size_full()
                    .bg(Rgba::from(theme.text.with_alpha(0.15)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, _, w, cx| {
                            if v.folder.is_some() && v.drag.is_none() && !v.folder_pages.pressed() {
                                v.commit_rename_now(cx);
                                v.dismiss_folder(cx.background_executor().now());
                                w.focus(&v.focus, cx);
                                cx.notify();
                            }
                            cx.stop_propagation();
                        }),
                    )
                    .on_drop(cx.listener(|v, item: &DragItem, w, cx| v.drop_active(item, w, cx))),
            )
            .child(panel);
        let title = if let Some(draft) = &self.rename {
            place_box(div(), g.title)
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .child(draft.frame.clone())
                .into_any_element()
        } else {
            let folder = id.to_owned();
            place_box(center_label(row.name, folder::name_font(m), w, cx), g.title)
                .id("folder-title")
                .occlude()
                .cursor_pointer()
                .on_click(cx.listener(move |v, _, w, cx| {
                    if v.folder.as_deref() == Some(&folder)
                        && v.drag.is_none()
                        && !v.folder_pages.pressed()
                    {
                        v.rename(&folder, w, cx)
                    }
                }))
                .into_any_element()
        };
        overlay = overlay.child(title);
        self.folder_indicator
            .set(g.pages, Some(self.folder_page), now, true);
        let ig = IndicatorGeometry::at(g.indicator, m.indicator_dot_size.max(1) as f64, g.pages);
        if g.pages > 1 && interactive {
            self.painted_folder_indicator = Some(ig);
        }
        if g.pages > 1 || self.folder_indicator.opacity() > 0. || self.folder_indicator.animating()
        {
            overlay = overlay.child(self.indicator_element(
                ig,
                &self.folder_indicator,
                IndicatorOwner::Folder(id.to_owned()),
                w,
                cx,
            ));
        }
        if !interactive {
            // A closing overlay remains modal and cannot reactivate a tile or
            // expose root input before the last closing frame.
            overlay = overlay.child(
                div()
                    .absolute()
                    .size_full()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
            );
        }
        Some(overlay.into_any_element())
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
        let now = cx.background_executor().now();
        self.sync_motion(&m, rows.len(), now);
        self.nav.selected = self.selected.resolve(&rows, self.nav.page, capacity);
        if self.painted_extent != (m.width, m.height) {
            self.cell_springs.clear();
            self.pending_cell_moves.clear();
        }
        self.painted_extent = (m.width, m.height);
        self.painted_root_tiles.clear();
        self.painted_cells.clear();
        self.painted_folder_panel = None;
        self.painted_root_indicator = None;
        self.painted_folder_indicator = None;
        self.painted_previews.clear();
        #[cfg(feature = "interaction-tests")]
        self.painted_marks.borrow_mut().clear();
        // Keep only active pulse state and its actual sampled frame.
        self.folder_pulses.retain(|id, pulse| {
            let f = pulse.sample(now);
            if !f.finished {
                self.painted_previews.insert(id.clone(), f);
                true
            } else {
                false
            }
        });
        self.folder_motion.sample(now);
        if self.closing_folder.is_some() && !self.folder_motion.animating() {
            self.clear_folder();
        }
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
            .on_scroll(cx.listener(|v, e: &gpui::ScrollEvent, w, cx| v.wheel(e, w, cx)))
            .on_drag_move(cx.listener(|v, e: &gpui::DragMoveEvent<DragItem>, w, cx| {
                let item = e.drag(cx).clone();
                v.update_drag(&item, e.event.position, w, cx);
            }))
            .on_drop(cx.listener(|v, item: &DragItem, w, cx| v.drop_active(item, w, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, e: &gpui::MouseDownEvent, w, cx| v.pointer_down(e, w, cx)),
            )
            .on_mouse_move(
                cx.listener(|v, e: &gpui::MouseMoveEvent, w, cx| v.pointer_move(e, w, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, e: &gpui::MouseUpEvent, w, cx| v.pointer_up(e, w, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|v, e: &gpui::MouseUpEvent, w, cx| {
                    if v.folder_pages.pressed() {
                        v.pointer_up(e, w, cx)
                    } else {
                        v.cancel_pointer(w, cx)
                    }
                }),
            );
        // MouseExited is a window event, not a hovered-Div event. GPUI's
        // ordinary on_mouse_exit checks a current hover hitbox after exit,
        // so it may miss this event. Paint a no-hitbox canvas to install the
        // capture listener for the actual window, without any idle redraw.
        let weak = cx.weak_entity();
        root = root.child(
            gpui::canvas(
                |_, _, _| (),
                move |_, _, w, _| {
                    let move_weak = weak.clone();
                    w.on_mouse_event(move |e: &gpui::MouseMoveEvent, phase, w, cx| {
                        if phase == gpui::DispatchPhase::Capture {
                            let _ = move_weak.update(cx, |v, cx| {
                                if v.indicator_owner.is_some() {
                                    if e.pressed_button == Some(MouseButton::Left) {
                                        v.indicator_pick(e.position, w, cx)
                                    } else {
                                        v.indicator_owner = None
                                    }
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            });
                        }
                    });
                    let up_weak = weak.clone();
                    w.on_mouse_event(move |e: &gpui::MouseUpEvent, phase, _, cx| {
                        if phase == gpui::DispatchPhase::Capture && e.button == MouseButton::Left {
                            let _ = up_weak.update(cx, |v, cx| {
                                if v.indicator_owner.take().is_some() {
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            });
                        }
                    });
                    w.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, w, cx| {
                        if phase == gpui::DispatchPhase::Capture {
                            let _ = weak.update(cx, |v, cx| v.leave_drag_target(w, cx));
                        }
                    });
                },
            )
            .absolute()
            .size_full(),
        );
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
                        // TODO: Source compact search header and semantic picker action.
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
                        .on_click(cx.listener(|v, e: &gpui::ClickEvent, _, cx| {
                            // A real picker click owns its press; a release
                            // arriving here from a root swipe does not.
                            if v.motion.pressed() {
                                return;
                            }
                            cx.stop_propagation();
                            v.open_menu(MenuTarget::Categories, e.position(), cx);
                        })),
                );
            }
        }
        // Actual cells and root order, not a name-sorted substitute.
        if rows.is_empty()
            && loaded
            && !searching
            && kind == Variant::Classic
            && category == FAVORITES
        {
            root = root.child(empty_favorites(m.grid_area, w, cx));
        } else if rows.is_empty() {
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
            let mut grid = place(div(), m.grid_area).overflow_hidden();
            let visible = self.motion.visible_pages(now);
            for page in visible {
                for (i, row) in rows
                    .iter()
                    .skip(page.page * capacity)
                    .take(capacity)
                    .enumerate()
                {
                    let r = m.cell_rect(i);
                    let base_slot =
                        BoxF::new(r.x as f64 + page.x, r.y as f64, r.w as f64, r.h as f64);
                    let (dx, dy) = self.cell_offset(&row.id, None, base_slot, now);
                    let slot =
                        BoxF::new(base_slot.x + dx, base_slot.y + dy, base_slot.w, base_slot.h);
                    let left =
                        (slot.x + (r.w - m.selection_width) as f64 / 2.).max(m.grid_area.x as f64);
                    let right = (slot.x + (r.w + m.selection_width) as f64 / 2.)
                        .min(m.grid_area.right() as f64);
                    let top = slot.y.max(m.grid_area.y as f64);
                    let bottom = slot.bottom().min(m.grid_area.bottom() as f64);
                    if left < right && top < bottom {
                        self.painted_root_tiles.push((left, top, right, bottom));
                        let icon = BoxF::new(
                            slot.x + ((r.w - m.icon_size) as f64 / 2. + 0.5).floor(),
                            slot.y + m.cell_padding_v.max(0) as f64,
                            m.icon_size as f64,
                            m.icon_size as f64,
                        );
                        self.painted_cells.push(PaintedCell {
                            id: row.id.clone(),
                            slot,
                            base_slot,
                            icon,
                            folder: None,
                        });
                    }
                    grid = grid.child(self.tile(
                        row,
                        r,
                        &m,
                        self.nav.selected == Some(page.page * capacity + i),
                        (
                            page.x + dx - m.grid_area.x as f64,
                            dy - m.grid_area.y as f64,
                        ),
                        page.x,
                        w,
                        cx,
                    ));
                }
            }
            root = root.child(grid);
        }
        self.root_indicator
            .set(pages, self.motion.page(), now, true);
        let r = m.indicator_row;
        let g = IndicatorGeometry::centered(
            BoxF::new(r.x as f64, r.y as f64, r.w as f64, r.h as f64),
            m.indicator_dot_size.max(1) as f64,
            pages,
        );
        if pages > 1 {
            self.painted_root_indicator = Some(g);
        }
        if pages > 0 && (self.root_indicator.opacity() > 0. || self.root_indicator.animating()) {
            root = root.child(self.indicator_element(
                g,
                &self.root_indicator,
                IndicatorOwner::Root,
                w,
                cx,
            ));
        }
        // The editor owns IME and selection. The presentation follows the
        // launcher metrics rather than the previous fixed-width field.
        root = root.child(
            place(div(), m.search_row)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w(px(m.search_field_width.max(0) as f32))
                        .max_w_full()
                        .child(self.search_frame.clone()),
                ),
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
        if let Some(id) = self.folder.clone().or_else(|| self.closing_folder.clone()) {
            if let Some(panel) = self.folder_panel(&id, &m, w, cx) {
                root = root.child(panel)
            } else {
                self.clear_folder();
            }
        }
        self.pending_cell_moves.clear();
        self.cell_springs.retain(|(parent, id), _| {
            self.painted_cells
                .iter()
                .any(|c| &c.folder == parent && &c.id == id)
        });
        self.schedule_frame(w, cx);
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
        root
    }
}

#[cfg(all(test, feature = "interaction-tests"))]
#[path = "ui_replay.rs"]
mod replay_tests;
