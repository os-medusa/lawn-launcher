//! Actual GPUI TestPlatform windows/input and rendered layout; no Wayland
//! socket, GPU, native authority, real application launch or host state.
use super::*;
use crate::model::App as CatalogApp;
use gpui::{MouseMoveEvent, TestApp, TestAppWindow, point};

fn fixture(
    kind: Variant,
    width: i32,
    height: i32,
    preview: bool,
    app_count: Option<usize>,
) -> (TestApp, TestAppWindow<Launcher>) {
    let mut app = TestApp::new();
    let (tx, _) = async_channel::unbounded();
    let mut session = Session::new(kind, preview, true, tx).unwrap();
    if let Some(count) = app_count {
        let mut model = Model::new(Layout::default());
        model.reconcile(
            (0..count)
                .map(|n| CatalogApp {
                    id: format!("app{n:02}"),
                    name: format!("Application {n:02}"),
                    categories: vec!["Utility".into()],
                    ..Default::default()
                })
                .collect(),
        );
        session.model = model;
    }
    let session = Rc::new(RefCell::new(session));
    let owned = session.clone();
    app.update(|cx| {
        lawn_toolkit::ui::init(cx);
        let mut visibility = Visibility::default();
        assert_eq!(visibility.request(Request::Show), Change::Open(1));
        assert!(visibility.complete(1, true));
        cx.set_global(Owner {
            session: owned,
            visibility,
            window: None,
            pending: None,
        });
    });
    let mut window = app.open_window_with_options(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(width as f32), px(height as f32)),
            })),
            app_id: Some(kind.app_id().into()),
            ..Default::default()
        },
        move |w, cx| Launcher::new(session, 1, w, cx),
    );
    window.draw();
    (app, window)
}
fn click(window: &mut TestAppWindow<Launcher>, x: f32, y: f32, button: MouseButton) {
    let p = point(px(x), px(y));
    window.simulate_mouse_move(p);
    window.draw();
    window.simulate_click(p, button);
    window.draw();
}
fn center(r: Rect) -> Point<Pixels> {
    point(
        px(r.x as f32 + r.w as f32 / 2.),
        px(r.y as f32 + r.h as f32 / 2.),
    )
}
// GPUI TestPlatform has no platform frame loop; draw() alone does not
// deliver scheduled next-frame callbacks. Exercise actual callbacks using
// the documented test API, after advancing the same virtual scheduler clock.
fn deliver_frame(app: &mut TestApp, window: &TestAppWindow<Launcher>) -> usize {
    let handle = window.handle().into();
    app.update(|cx| {
        cx.update_window(handle, |_, w, cx| w.simulate_next_frame(cx))
            .unwrap()
    })
}
fn advance_frame(app: &mut TestApp, window: &mut TestAppWindow<Launcher>, duration: Duration) {
    app.advance_clock(duration);
    let callbacks = deliver_frame(app, window);
    assert!(
        callbacks > 0,
        "active animation must request a platform frame"
    );
    window.draw();
}
fn ids(window: &TestAppWindow<Launcher>) -> Vec<String> {
    window.read(|v, _| {
        v.session
            .borrow()
            .rows()
            .iter()
            .map(|r| r.id.clone())
            .collect()
    })
}
#[test]
fn classic_real_sidebar_click_favorites_then_all_preserves_order() {
    let (_app, mut w) = fixture(Variant::Classic, 800, 500, true, None);
    let m = Metrics::classic(800, 500);
    assert_eq!(ids(&w), ["beta", "folder:1", "alpha"]);
    click(
        &mut w,
        (m.sidebar.x + 50) as f32,
        (m.sidebar.y + 17) as f32,
        MouseButton::Left,
    );
    assert_eq!(
        w.read(|v, _| v.session.borrow().model.category().to_owned()),
        FAVORITES
    );
    assert_eq!(ids(&w), ["alpha"]);
    click(
        &mut w,
        (m.sidebar.x + 50) as f32,
        (m.sidebar.y + 35 + 13 + m.grid_header.h + 17) as f32,
        MouseButton::Left,
    );
    assert_eq!(ids(&w), ["beta", "folder:1", "alpha"]);
}
#[test]
fn actual_grid_keyboard_folder_escape_and_dry_run_launch() {
    let (_app, mut w) = fixture(Variant::Classic, 800, 500, true, None);
    w.simulate_keystrokes("right right enter");
    w.draw();
    assert_eq!(w.read(|v, _| v.folder.clone()).as_deref(), Some("folder:1"));
    w.simulate_keystrokes("right enter");
    w.draw();
    let status = w.read(|v, _| v.session.borrow().status.clone()).unwrap();
    assert!(status.contains("Терминал") && status.contains("Preview"));
    assert_eq!(w.read(|v, _| v.folder.clone()).as_deref(), Some("folder:1"));
    w.simulate_keystroke("escape");
    w.draw();
    assert!(w.read(|v, _| v.folder.is_none()));
    assert_eq!(ids(&w), ["beta", "folder:1", "alpha"]);
}
#[test]
fn fullscreen_real_cyrillic_typing_search_and_enter_not_ascii_only() {
    let (app, mut w) = fixture(Variant::FullScreen, 1200, 720, true, None);
    w.simulate_input("терминал");
    app.advance_clock(Duration::from_millis(160));
    w.draw();
    assert_eq!(ids(&w), ["terminal"]);
    w.simulate_keystroke("enter");
    w.draw();
    let status = w.read(|v, _| v.session.borrow().status.clone()).unwrap();
    assert!(status.contains("Терминал") && status.contains("Preview"));
    assert_eq!(
        w.read(|v, _| v.session.borrow().model.category().to_owned()),
        ALL
    );
}
#[test]
fn compact_picker_keyboard_and_context_favorite_action() {
    let (_app, mut w) = fixture(Variant::Classic, 390, 360, true, None);
    w.simulate_keystroke("f4");
    w.draw();
    assert!(w.read(|v, _| matches!(
        v.menu.as_ref().map(|m| &m.target),
        Some(MenuTarget::Categories)
    )));
    w.simulate_keystroke("enter");
    w.draw();
    assert_eq!(ids(&w), ["alpha"]);
    assert_eq!(
        w.read(|v, _| v.session.borrow().model.category().to_owned()),
        FAVORITES
    );
    let m = Metrics::classic(390, 360);
    let p = center(m.cell_rect(0));
    click(&mut w, f32::from(p.x), f32::from(p.y), MouseButton::Right);
    let choice = w.read(|v, _| {
        let menu = v.menu.as_ref().expect("actual item context menu");
        v.menu_rows(&menu.target)
            .iter()
            .position(|(_, a)| matches!(a,Action::Favorite(id,false)if id=="alpha"))
            .unwrap()
    });
    for _ in 0..choice {
        w.simulate_keystroke("down");
    }
    w.simulate_keystroke("enter");
    w.draw();
    assert!(ids(&w).is_empty());
    assert!(!w.read(|v, _| v.session.borrow().model.is_favorite("alpha")));
}
#[test]
fn actual_wheel_turns_one_page_and_resize_never_activates_stale_id() {
    let (_app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(35));
    w.simulate_mouse_move(point(px(500.), px(180.)));
    w.draw();
    w.simulate_scroll(point(px(500.), px(180.)), point(px(0.), px(-125.)));
    w.draw();
    assert_eq!(w.read(|v, _| v.nav.page), 1);
    w.simulate_keystroke("right");
    w.draw();
    let old = w.read(|v, _| v.nav.selected.unwrap());
    assert_eq!(old, 24);
    w.simulate_resize(size(px(390.), px(360.)));
    w.draw();
    // Current capacity/visible page may change; the old selected index is
    // no longer on the displayed page. Enter must not launch another app.
    assert!(w.read(|v, _| v.nav.selected.is_none()));
    w.simulate_keystroke("enter");
    w.draw();
    assert!(w.read(|v, _| v.session.borrow().status.is_none()));
}
#[test]
fn real_pointer_drop_merges_target_first_without_launch() {
    let (_app, mut w) = fixture(Variant::Classic, 800, 500, true, None);
    let m = Metrics::classic(800, 500);
    let from = center(m.cell_rect(0));
    let slot = m.cell_rect(2);
    let target = point(
        px((slot.x + slot.w / 2) as f32),
        px((slot.y + m.cell_padding_v + m.icon_size / 2) as f32),
    );
    w.simulate_mouse_move(from);
    w.draw();
    w.simulate_mouse_down(from, MouseButton::Left);
    let intermediate = point(from.x + px(15.), from.y);
    w.simulate_event(MouseMoveEvent {
        position: intermediate,
        modifiers: Default::default(),
        pressed_button: Some(MouseButton::Left),
    });
    w.draw();
    w.simulate_event(MouseMoveEvent {
        position: target,
        modifiers: Default::default(),
        pressed_button: Some(MouseButton::Left),
    });
    w.draw();
    w.simulate_mouse_up(target, MouseButton::Left);
    w.draw();
    let rows = w.read(|v, _| v.session.borrow().model.ordered_rows());
    assert!(rows.iter().any(
        |r| r.children.iter().map(|c| c.id.as_str()).collect::<Vec<_>>() == ["alpha", "beta"]
    ));
    assert!(w.read(|v, _| v.session.borrow().status.is_none()));
}
#[test]
fn fullscreen_preview_blank_click_keeps_ordinary_window_open() {
    let (app, mut w) = fixture(Variant::FullScreen, 1200, 720, true, None);
    click(&mut w, 5., 5., MouseButton::Left);
    assert_eq!(app.read(|cx| cx.windows().len()), 1);
}

#[test]
fn actual_page_tween_renders_neighbor_and_transformed_tile_receives_its_own_click() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(60));
    let m = Metrics::classic(800, 500);
    w.simulate_mouse_move(point(px(500.), px(180.)));
    w.draw();
    w.simulate_scroll(point(px(500.), px(180.)), point(px(0.), px(-125.)));
    w.draw();
    assert_eq!(w.read(|v, _| v.nav.page), 1);
    assert_eq!(w.read(|v, _| v.motion.content_x()), 0.);
    // Same-direction wheel while source slide is settling must not skip a page.
    w.simulate_scroll(point(px(500.), px(180.)), point(px(0.), px(-125.)));
    w.draw();
    assert_eq!(w.read(|v, _| v.nav.page), 1);
    advance_frame(&mut app, &mut w, Duration::from_millis(150));
    assert!((w.read(|v, _| v.motion.content_x()) - 400.).abs() < 0.1);
    let target = center(m.cell_rect(0));
    let x = f32::from(target.x) + 400.;
    assert!(x < m.grid_area.right() as f32);
    // At half-slide the new page's first real tile is actually under this
    // transformed cursor. No stale index, no old-page launch, no sidebar bleed.
    click(&mut w, x, f32::from(target.y), MouseButton::Left);
    assert!(
        w.read(|v, _| v.session.borrow().status.clone())
            .unwrap()
            .contains("Application 24")
    );
    advance_frame(&mut app, &mut w, Duration::from_millis(160));
    assert_eq!(w.read(|v, _| v.motion.content_x()), 800.);
    assert!(!w.read(|v, _| v.motion.animating()));
    assert_eq!(
        deliver_frame(&mut app, &w),
        0,
        "no idle frame demand after slide"
    );
}
#[test]
fn actual_background_swipe_has_no_threshold_jump_then_advances_one_page() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(60));
    let p = |x| point(px(x), px(8.));
    w.simulate_mouse_move(p(700.));
    w.draw();
    w.simulate_mouse_down(p(700.), MouseButton::Left);
    assert!(w.read(|v, _| v.motion.pressed()));
    w.simulate_event(MouseMoveEvent {
        position: p(688.),
        modifiers: Default::default(),
        pressed_button: Some(MouseButton::Left),
    });
    w.draw();
    assert!(w.read(|v, _| v.motion.swiping()));
    assert_eq!(w.read(|v, _| v.motion.content_x()), 0.);
    app.advance_clock(Duration::from_millis(20));
    w.simulate_event(MouseMoveEvent {
        position: p(500.),
        modifiers: Default::default(),
        pressed_button: Some(MouseButton::Left),
    });
    w.draw();
    assert!((w.read(|v, _| v.motion.content_x()) - 188.).abs() < 0.1);
    app.advance_clock(Duration::from_millis(20));
    w.simulate_event(MouseMoveEvent {
        position: p(430.),
        modifiers: Default::default(),
        pressed_button: Some(MouseButton::Left),
    });
    w.draw();
    w.simulate_mouse_up(p(420.), MouseButton::Left);
    w.draw();
    assert_eq!(w.read(|v, _| v.nav.page), 1);
    assert!(w.read(|v, _| v.motion.animating()));
    assert!(!w.read(|v, _| v.motion.pressed()));
    assert!(w.read(|v, _| v.session.borrow().status.is_none()));
    advance_frame(&mut app, &mut w, Duration::from_millis(310));
    assert_eq!(w.read(|v, _| v.motion.content_x()), 800.);
    assert!(!w.read(|v, _| v.motion.animating()));
}
#[test]
fn actual_normal_fullscreen_blank_click_dismisses_but_classic_does_not() {
    let (app, mut w) = fixture(Variant::Classic, 800, 500, false, None);
    click(&mut w, 5., 5., MouseButton::Left);
    assert_eq!(app.read(|cx| cx.windows().len()), 1);
    let (app, mut w) = fixture(Variant::FullScreen, 1200, 720, false, None);
    // Do not draw the closed window again after release.
    let p = point(px(5.), px(5.));
    w.simulate_mouse_move(p);
    w.draw();
    w.simulate_click(p, MouseButton::Left);
    assert_eq!(app.read(|cx| cx.windows().len()), 0);
}
#[test]
fn actual_wheel_notches_accumulate_vertical_priority_not_big_horizontal() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(60));
    let pos = point(px(500.), px(180.));
    w.simulate_mouse_move(pos);
    w.draw();
    for n in 0..3 {
        w.simulate_event(gpui::ScrollEvent {
            position: pos,
            delta: gpui::ScrollDelta::Lines(point(-30., -1.)),
            modifiers: Default::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        w.draw();
        assert_eq!(w.read(|v, _| v.nav.page), if n < 2 { 0 } else { 1 });
        app.advance_clock(Duration::from_millis(30));
    }
    advance_frame(&mut app, &mut w, Duration::from_millis(310));
    assert_eq!(w.read(|v, _| v.motion.content_x()), 800.);
}

#[test]
fn pointer_between_frames_uses_last_painted_tile_not_future_tween_offset() {
    let (app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(60));
    let m = Metrics::classic(800, 500);
    w.simulate_mouse_move(point(px(500.), px(180.)));
    w.draw();
    w.simulate_scroll(point(px(500.), px(180.)), point(px(0.), px(-125.)));
    w.draw();
    assert_eq!(w.read(|v, _| v.motion.content_x()), 0.);
    // Advance time but deliberately DO NOT deliver/render the next frame.
    // The visible surface is still page zero. Newly sampled motion must
    // not reinterpret a press on its actual old hitbox as background.
    app.advance_clock(Duration::from_millis(150));
    let p = center(m.cell_rect(0));
    w.simulate_mouse_down(p, MouseButton::Left);
    assert!(!w.read(|v, _| v.motion.pressed()));
    w.simulate_mouse_up(p, MouseButton::Left);
    assert!(
        w.read(|v, _| v.session.borrow().status.clone())
            .unwrap()
            .contains("Application 00")
    );
}
#[test]
fn actual_reorder_hold_blocks_wheel_until_source_settle_duration() {
    let (app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(60));
    let m = Metrics::classic(800, 500);
    let from = center(m.cell_rect(0));
    let to = center(m.cell_rect(2));
    w.simulate_mouse_move(from);
    w.draw();
    w.simulate_mouse_down(from, MouseButton::Left);
    w.simulate_event(MouseMoveEvent {
        position: point(from.x + px(15.), from.y),
        modifiers: Default::default(),
        pressed_button: Some(MouseButton::Left),
    });
    w.draw();
    w.simulate_event(MouseMoveEvent {
        position: to,
        modifiers: Default::default(),
        pressed_button: Some(MouseButton::Left),
    });
    w.draw();
    w.simulate_mouse_up(to, MouseButton::Left);
    w.draw();
    assert!(w.read(|v, cx| v.motion.settling(cx.background_executor().now())));
    let pos = point(px(500.), px(200.));
    w.simulate_mouse_move(pos);
    w.draw();
    w.simulate_scroll(pos, point(px(0.), px(-125.)));
    w.draw();
    assert_eq!(w.read(|v, _| v.nav.page), 0);
    app.advance_clock(Duration::from_millis(280));
    w.simulate_scroll(pos, point(px(0.), px(-125.)));
    w.draw();
    assert_eq!(w.read(|v, _| v.nav.page), 1);
}

#[test]
fn compact_picker_cannot_swallow_owned_background_swipe_release() {
    let (mut app, mut w) = fixture(Variant::Classic, 390, 360, true, Some(35));
    let m = Metrics::classic(390, 360);
    let p = |x, y| point(px(x), px(y));
    w.simulate_mouse_move(p(350., 5.));
    w.draw();
    w.simulate_mouse_down(p(350., 5.), MouseButton::Left);
    w.simulate_event(MouseMoveEvent {
        position: p(338., 5.),
        modifiers: Default::default(),
        pressed_button: Some(MouseButton::Left),
    });
    w.draw();
    app.advance_clock(Duration::from_millis(20));
    w.simulate_event(MouseMoveEvent {
        position: p(200., 5.),
        modifiers: Default::default(),
        pressed_button: Some(MouseButton::Left),
    });
    w.draw();
    assert!(w.read(|v, _| v.motion.swiping()));
    app.advance_clock(Duration::from_millis(20));
    let picker = p((m.grid_header.x + 50) as f32, (m.grid_header.y + 10) as f32);
    w.simulate_mouse_up(picker, MouseButton::Left);
    w.draw();
    assert!(
        w.read(|v, _| v.menu.is_none()),
        "raw release must not open category picker"
    );
    assert!(
        !w.read(|v, _| v.motion.pressed()),
        "owning swipe must receive release"
    );
    assert_eq!(w.read(|v, _| v.nav.page), 1);
    advance_frame(&mut app, &mut w, Duration::from_millis(310));
    assert_eq!(w.read(|v, _| v.motion.content_x()), 390.);
    click(
        &mut w,
        f32::from(picker.x),
        f32::from(picker.y),
        MouseButton::Left,
    );
    assert!(w.read(|v, _| matches!(
        v.menu.as_ref().map(|m| &m.target),
        Some(MenuTarget::Categories)
    )));
}
#[test]
fn owned_background_swipe_rejects_overlay_open_and_tile_release_launch() {
    let (app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(60));
    let p = |x, y| point(px(x), px(y));
    w.simulate_mouse_move(p(700., 8.));
    w.draw();
    w.simulate_mouse_down(p(700., 8.), MouseButton::Left);
    // Before threshold crossing the press already owns the gesture:
    // another physical scroll must not cancel that pending press.
    w.simulate_scroll(p(700., 8.), point(px(0.), px(-125.)));
    w.draw();
    assert!(w.read(|v, _| v.motion.pressed()));
    assert_eq!(w.read(|v, _| v.nav.page), 0);
    w.simulate_event(MouseMoveEvent {
        position: p(688., 8.),
        modifiers: Default::default(),
        pressed_button: Some(MouseButton::Left),
    });
    w.draw();
    app.advance_clock(Duration::from_millis(20));
    w.simulate_event(MouseMoveEvent {
        position: p(510., 8.),
        modifiers: Default::default(),
        pressed_button: Some(MouseButton::Left),
    });
    w.draw();
    assert!(w.read(|v, _| v.motion.swiping()));
    w.simulate_keystroke("f4");
    w.draw();
    assert!(
        w.read(|v, _| v.menu.is_none()),
        "a second input cannot steal the gesture"
    );
    assert!(w.read(|v, _| v.motion.pressed()));
    app.advance_clock(Duration::from_millis(20));
    // Release directly over a real transformed card, not a blank region.
    let r = w.read(|v, _| {
        v.painted_root_tiles
            .iter()
            .find(|&&(l, _, r, _)| r - l > 30.)
            .copied()
            .unwrap()
    });
    w.simulate_mouse_up(
        p(((r.0 + r.2) / 2.) as f32, ((r.1 + r.3) / 2.) as f32),
        MouseButton::Left,
    );
    w.draw();
    assert!(!w.read(|v, _| v.motion.pressed()));
    assert!(
        w.read(|v, _| v.session.borrow().status.is_none()),
        "release of background swipe cannot activate a tile"
    );
}

fn painted_icon(w: &TestAppWindow<Launcher>, id: &str) -> Point<Pixels> {
    w.read(|v, _| {
        let c = v
            .painted_cells
            .iter()
            .find(|c| c.id == id)
            .expect("painted icon");
        let (x, y) = c.icon.center();
        point(px(x as f32), px(y as f32))
    })
}
fn drag_move(w: &mut TestAppWindow<Launcher>, p: Point<Pixels>) {
    w.simulate_event(MouseMoveEvent {
        position: p,
        modifiers: Default::default(),
        pressed_button: Some(MouseButton::Left),
    });
    w.draw();
}
fn begin_drag(w: &mut TestAppWindow<Launcher>, p: Point<Pixels>, onto: Point<Pixels>) {
    w.simulate_mouse_move(p);
    w.draw();
    w.simulate_mouse_down(p, MouseButton::Left);
    drag_move(w, point(p.x + px(15.), p.y));
    drag_move(w, onto);
    assert!(w.read(|v, _| v.drag.is_some()));
}
#[test]
fn actual_folder_open_and_close_transform_and_modal_fade_ends_frames() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, None);
    let origin = painted_icon(&w, "folder:1");
    click(
        &mut w,
        f32::from(origin.x),
        f32::from(origin.y),
        MouseButton::Left,
    );
    assert_eq!(
        w.read(|v, _| v.folder.as_deref().map(str::to_owned)),
        Some("folder:1".into())
    );
    let first = w.read(|v, _| v.painted_folder_panel.unwrap());
    assert!((first.center().0 - f32::from(origin.x) as f64).abs() < 1.);
    assert!((first.center().1 - f32::from(origin.y) as f64).abs() < 1.);
    advance_frame(&mut app, &mut w, folder::OPEN_DURATION / 2);
    assert_eq!(w.read(|v, _| v.folder_motion.progress()), 0.875);
    let mid = w.read(|v, _| v.painted_folder_panel.unwrap());
    assert!(mid.w > first.w);
    advance_frame(&mut app, &mut w, folder::OPEN_DURATION / 2);
    let full = w.read(|v, _| v.painted_folder_panel.unwrap());
    assert!(full.w > mid.w);
    assert_eq!(
        full.w,
        (4 * Metrics::classic(800, 500).cell_width + 2 * Metrics::classic(800, 500).cell_spacing)
            as f64
    );
    assert_eq!(deliver_frame(&mut app, &w), 0);
    w.simulate_keystroke("escape");
    w.draw();
    assert!(w.read(|v, _| v.folder.is_none() && v.closing_folder.is_some()));
    // Real modal closing blocks Enter from launching an underlying tile.
    w.simulate_keystrokes("right enter");
    w.draw();
    assert!(w.read(|v, _| v.session.borrow().status.is_none()));
    advance_frame(&mut app, &mut w, folder::CLOSE_DURATION / 2);
    assert_eq!(w.read(|v, _| v.folder_motion.progress()), 0.125);
    advance_frame(&mut app, &mut w, folder::CLOSE_DURATION / 2);
    assert!(w.read(|v, _| v.closing_folder.is_none() && v.painted_folder_panel.is_none()));
    assert_eq!(deliver_frame(&mut app, &w), 0);
}
#[test]
fn actual_folder_paging_draws_neighbors_and_rejects_second_wheel_during_slide() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(35));
    w.update(|v, _, cx| {
        let mut s = v.session.borrow_mut();
        let id = s.model.merge_named("app01", "app00", "Group").unwrap();
        for i in 2..25 {
            assert!(s.model.move_to_folder(&format!("app{i:02}"), &id));
        }
        cx.notify();
    });
    w.draw();
    let id = ids(&w)[0].clone();
    let p = painted_icon(&w, &id);
    click(&mut w, f32::from(p.x), f32::from(p.y), MouseButton::Left);
    advance_frame(&mut app, &mut w, folder::OPEN_DURATION);
    let panel = w.read(|v, _| v.painted_folder_panel.unwrap());
    let p = point(
        px((panel.x + panel.w / 2.) as f32),
        px((panel.y + panel.h / 2.) as f32),
    );
    w.simulate_mouse_move(p);
    w.draw();
    w.simulate_scroll(p, point(px(0.), px(-125.)));
    w.draw();
    assert_eq!(w.read(|v, _| v.folder_page), 1);
    w.simulate_scroll(p, point(px(0.), px(-125.)));
    w.draw();
    assert_eq!(w.read(|v, _| v.folder_page), 1);
    advance_frame(&mut app, &mut w, Duration::from_millis(150));
    assert!((w.read(|v, _| v.folder_pages.content_x()) - panel.w / 2.).abs() < 0.01);
    assert!(w.read(|v, _| {
        v.painted_cells
            .iter()
            .any(|c| c.folder.is_some() && c.id == "app12")
    }));
    advance_frame(&mut app, &mut w, Duration::from_millis(150));
    let target = painted_icon(&w, "app12");
    click(
        &mut w,
        f32::from(target.x),
        f32::from(target.y),
        MouseButton::Left,
    );
    assert!(w.read(|v, _| {
        v.session
            .borrow()
            .status
            .as_ref()
            .unwrap()
            .contains("Application 12")
    }));
}
#[test]
fn actual_drag_hover_reorder_delayed_and_escape_rolls_back_with_new_catalog() {
    let (app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(35));
    let original = ids(&w);
    let m = Metrics::classic(800, 500);
    let start = painted_icon(&w, "app00");
    let r = m.cell_rect(2);
    // Hover the slot, outside its icon rectangle: reorder, not merge.
    let target = point(px((r.x + r.w / 2) as f32), px((r.bottom() - 2) as f32));
    begin_drag(&mut w, start, target);
    assert!(w.read(|v,_|matches!(v.drag.as_ref().unwrap().timing.target(),DropTarget::Reorder(id)if id=="app02")));
    app.advance_clock(Duration::from_millis(449));
    w.draw();
    assert_eq!(ids(&w), original);
    app.advance_clock(Duration::from_millis(1));
    w.draw();
    assert_eq!(&ids(&w)[..3], ["app01", "app02", "app00"]);
    assert!(w.read(|v, _| v.session.borrow().model.has_active_reorder()));
    // Simulate a genuine new catalog during drag; cancellation rolls back
    // only the structural reorder, not new app and badge.
    w.update(|v, w, cx| {
        let apps = (0..36)
            .map(|n| CatalogApp {
                id: format!("app{n:02}"),
                name: format!("Application {n:02}"),
                categories: vec!["Utility".into()],
                ..Default::default()
            })
            .collect();
        v.session.borrow_mut().model.reconcile(apps);
        v.reconcile_after_model_change(w, cx);
    });
    w.draw();
    w.simulate_keystroke("escape");
    w.draw();
    let after = ids(&w);
    assert_eq!(&after[..35], &original);
    assert_eq!(after[35], "app35");
    assert!(w.read(
        |v, _| v.session.borrow().model.row("app35").unwrap().new_installed
            && !v.session.borrow().model.has_active_reorder()
            && v.drag.is_none()
    ));
}
#[test]
fn actual_drag_edge_waits_600ms_then_repeats_and_releases_on_valid_grid() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(60));
    let original = ids(&w);
    let m = Metrics::classic(800, 500);
    let start = painted_icon(&w, "app00");
    let edge = point(
        px((m.grid_area.right() - 2) as f32),
        px((m.grid_area.y + 10) as f32),
    );
    begin_drag(&mut w, start, edge);
    assert!(w.read(|v, _| matches!(
        v.drag.as_ref().unwrap().timing.target(),
        DropTarget::Edge(1)
    )));
    app.advance_clock(Duration::from_millis(599));
    w.draw();
    assert_eq!(w.read(|v, _| v.nav.page), 0);
    app.advance_clock(Duration::from_millis(1));
    w.draw();
    assert_eq!(w.read(|v, _| v.nav.page), 1);
    advance_frame(&mut app, &mut w, Duration::from_millis(300));
    app.advance_clock(Duration::from_millis(300));
    w.draw();
    assert_eq!(w.read(|v, _| v.nav.page), 2);
    w.simulate_mouse_up(edge, MouseButton::Left);
    w.draw();
    assert!(w.read(|v, _| v.drag.is_none() && !v.session.borrow().model.has_active_reorder()));
    assert_eq!(ids(&w), original);
    app.advance_clock(Duration::from_secs(2));
    w.draw();
    assert_eq!(w.read(|v, _| v.nav.page), 2);
}
#[test]
fn actual_icon_merge_does_not_fire_on_hover_only() {
    let (app, mut w) = fixture(Variant::Classic, 800, 500, true, None);
    let start = painted_icon(&w, "beta");
    let target = painted_icon(&w, "alpha");
    begin_drag(&mut w, start, target);
    assert!(w.read(|v,_|matches!(v.drag.as_ref().unwrap().timing.target(),DropTarget::Merge(id)if id=="alpha")));
    app.advance_clock(Duration::from_secs(2));
    w.draw();
    assert_eq!(ids(&w), ["beta", "folder:1", "alpha"]);
    w.simulate_mouse_up(target, MouseButton::Left);
    w.draw();
    assert!(w.read(
        |v, _| v.session.borrow().model.ordered_rows().iter().any(|r| {
            r.children.iter().map(|c| c.id.as_str()).collect::<Vec<_>>() == ["alpha", "beta"]
        }) && v.drag.is_none()
    ));
}

#[test]
fn actual_folder_background_swipe_releasing_outside_panel_settles_not_dismisses() {
    let (mut app, mut w) = fixture(Variant::FullScreen, 1200, 720, true, Some(35));
    w.update(|v, _, cx| {
        let mut s = v.session.borrow_mut();
        let id = s.model.merge_named("app01", "app00", "Group").unwrap();
        for i in 2..26 {
            assert!(s.model.move_to_folder(&format!("app{i:02}"), &id));
        }
        cx.notify();
    });
    w.draw();
    let id = ids(&w)[0].clone();
    let icon = painted_icon(&w, &id);
    click(
        &mut w,
        f32::from(icon.x),
        f32::from(icon.y),
        MouseButton::Left,
    );
    advance_frame(&mut app, &mut w, folder::OPEN_DURATION);
    let panel = w.read(|v, _| v.painted_folder_panel.unwrap());
    let py = px((panel.y + 2.) as f32);
    let press = point(px((panel.right() - 2.) as f32), py);
    w.simulate_mouse_move(press);
    w.draw();
    w.simulate_mouse_down(press, MouseButton::Left);
    assert!(w.read(|v, _| v.folder_pages.pressed()));
    drag_move(&mut w, point(press.x - px(20.), py));
    app.advance_clock(Duration::from_millis(30));
    drag_move(&mut w, point(press.x - px(100.), py));
    app.advance_clock(Duration::from_millis(30));
    let outside = point(px((panel.x - 10.) as f32), py);
    drag_move(&mut w, outside);
    w.simulate_mouse_up(outside, MouseButton::Left);
    w.draw();
    assert!(w.read(|v, _| v.folder.as_deref() == Some(&id)
        && !v.folder_pages.pressed()
        && v.folder_page == 1));
    advance_frame(&mut app, &mut w, Duration::from_millis(300));
    assert_eq!(deliver_frame(&mut app, &w), 0);
}
#[test]
fn actual_folder_extract_cancel_outside_window_restores_structure() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, None);
    let original = w.read(|v, _| v.session.borrow().model.layout().clone());
    let icon = painted_icon(&w, "folder:1");
    click(
        &mut w,
        f32::from(icon.x),
        f32::from(icon.y),
        MouseButton::Left,
    );
    advance_frame(&mut app, &mut w, folder::OPEN_DURATION);
    let child = painted_icon(&w, "terminal");
    let outside = point(px(550.), px(10.));
    begin_drag(&mut w, child, outside);
    assert!(w.read(
        |v, _| v.folder.is_none() && v.session.borrow().model.folder_of("terminal").is_none()
    ));
    let beyond = point(px(900.), px(520.));
    drag_move(&mut w, beyond);
    w.simulate_mouse_up(beyond, MouseButton::Left);
    w.draw();
    app.advance_clock(Duration::from_millis(10));
    w.draw();
    assert!(w.read(|v, _| v.drag.is_none() && !v.session.borrow().model.has_active_reorder()));
    assert_eq!(
        w.read(|v, _| v.session.borrow().model.layout().clone()),
        original
    );
}
#[test]
fn actual_timed_reorder_drop_does_not_apply_destination_twice() {
    let (app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(35));
    let m = Metrics::classic(800, 500);
    let r = m.cell_rect(2);
    let target = point(px((r.x + r.w / 2) as f32), px((r.bottom() - 2) as f32));
    let start = painted_icon(&w, "app00");
    begin_drag(&mut w, start, target);
    app.advance_clock(Duration::from_millis(450));
    w.draw();
    let intermediate = ids(&w);
    assert_eq!(&intermediate[..3], ["app01", "app02", "app00"]);
    w.simulate_mouse_up(target, MouseButton::Left);
    w.draw();
    assert_eq!(ids(&w), intermediate);
    assert!(w.read(|v, _| v.drag.is_none() && !v.session.borrow().model.has_active_reorder()));
}

#[test]
fn actual_drag_native_mouse_exit_event_stops_pending_edge_without_move() {
    let (app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(60));
    let m = Metrics::classic(800, 500);
    let edge = point(
        px((m.grid_area.right() - 2) as f32),
        px((m.grid_area.y + 10) as f32),
    );
    let from = painted_icon(&w, "app00");
    begin_drag(&mut w, from, edge);
    app.advance_clock(Duration::from_millis(300));
    w.draw();
    w.simulate_event(gpui::MouseExitEvent {
        position: point(px(805.), edge.y),
        pressed_button: Some(MouseButton::Left),
        modifiers: Default::default(),
    });
    w.draw();
    assert!(w.read(|v, _| v.drag.as_ref().unwrap().timing.deadline().is_none()));
    app.advance_clock(Duration::from_secs(1));
    w.draw();
    assert_eq!(w.read(|v, _| v.nav.page), 0);
    drag_move(&mut w, edge);
    app.advance_clock(Duration::from_millis(599));
    w.draw();
    assert_eq!(w.read(|v, _| v.nav.page), 0);
    app.advance_clock(Duration::from_millis(1));
    w.draw();
    assert_eq!(w.read(|v, _| v.nav.page), 1);
    w.simulate_mouse_up(edge, MouseButton::Left);
    w.draw();
    assert!(w.read(|v, _| v.drag.is_none()));
}
#[test]
fn actual_folder_indicator_owns_its_click_instead_of_backdrop() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(35));
    w.update(|v, _, cx| {
        let mut s = v.session.borrow_mut();
        let id = s.model.merge_named("app01", "app00", "Group").unwrap();
        for i in 2..25 {
            assert!(s.model.move_to_folder(&format!("app{i:02}"), &id));
        }
        cx.notify();
    });
    w.draw();
    let id = ids(&w)[0].clone();
    let icon = painted_icon(&w, &id);
    click(
        &mut w,
        f32::from(icon.x),
        f32::from(icon.y),
        MouseButton::Left,
    );
    advance_frame(&mut app, &mut w, folder::OPEN_DURATION);
    let center = w.update(|v, w, cx| {
        v.folder_geometry(&v.metrics(w), 25, w, cx)
            .indicator
            .center()
    });
    click(&mut w, center.0 as f32, center.1 as f32, MouseButton::Left);
    assert!(w.read(|v, _| v.folder.as_deref() == Some(&id) && v.folder_page == 1));
}
#[test]
fn actual_folder_name_escape_discards_and_outside_press_commits() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, None);
    let icon = painted_icon(&w, "folder:1");
    click(
        &mut w,
        f32::from(icon.x),
        f32::from(icon.y),
        MouseButton::Left,
    );
    advance_frame(&mut app, &mut w, folder::OPEN_DURATION);
    let title = w.update(|v, w, cx| v.folder_geometry(&v.metrics(w), 2, w, cx).title.center());
    click(&mut w, title.0 as f32, title.1 as f32, MouseButton::Left);
    assert!(w.read(|v, _| v.rename.is_some()));
    w.simulate_keystroke("ctrl-a");
    w.simulate_input("Replacement");
    let draft = w.read(|v, cx| {
        v.rename
            .as_ref()
            .unwrap()
            .state
            .read(cx)
            .value()
            .to_string()
    });
    assert_ne!(draft, "Tools");
    w.simulate_keystroke("escape");
    w.draw();
    assert!(w.read(|v, _| v.folder.is_none()
        && v.closing_folder.is_some()
        && v.session.borrow().model.row("folder:1").unwrap().name == "Tools"));
    advance_frame(&mut app, &mut w, folder::CLOSE_DURATION);
    let icon = painted_icon(&w, "folder:1");
    click(
        &mut w,
        f32::from(icon.x),
        f32::from(icon.y),
        MouseButton::Left,
    );
    advance_frame(&mut app, &mut w, folder::OPEN_DURATION);
    click(&mut w, title.0 as f32, title.1 as f32, MouseButton::Left);
    assert!(w.read(|v, _| v.rename.is_some()));
    w.simulate_keystroke("ctrl-a");
    w.simulate_input("Revised");
    let draft = w.read(|v, cx| {
        v.rename
            .as_ref()
            .unwrap()
            .state
            .read(cx)
            .value()
            .to_string()
    });
    assert_ne!(draft, "Tools");
    click(&mut w, 5., 5., MouseButton::Left);
    assert_eq!(
        w.read(|v, _| v.session.borrow().model.row("folder:1").unwrap().name),
        draft
    );
    assert!(w.read(|v, _| v.folder.is_none() && v.closing_folder.is_some()));
}
fn point_for_box(r: BoxF) -> Point<Pixels> {
    let (x, y) = r.center();
    point(px(x as f32), px(y as f32))
}
#[test]
fn actual_root_indicator_picks_on_press_and_moves_while_owned_alpha_tracks_source() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(60));
    let g = w.read(|v, _| v.painted_root_indicator.unwrap());
    assert_eq!(g.count, 3);
    assert_eq!(w.read(|v, _| v.root_indicator.alpha(0)), 1.);
    let p1 = point_for_box(g.dot_rect(1));
    let p2 = point_for_box(g.dot_rect(2));
    w.simulate_mouse_move(p1);
    w.draw();
    w.simulate_mouse_down(p1, MouseButton::Left);
    w.draw();
    assert!(w.read(|v, _| v.nav.page == 1 && v.indicator_owner == Some(IndicatorOwner::Root)));
    advance_frame(&mut app, &mut w, Duration::from_millis(80));
    assert_eq!(w.read(|v, _| v.root_indicator.alpha(0)), 0.75);
    assert_eq!(w.read(|v, _| v.root_indicator.alpha(1)), 0.75);
    // Source pointerMove's pick tests x only after the actual press, so
    // selection still follows the indicator while dragging above its row.
    drag_move(&mut w, point(p2.x, px(180.)));
    assert_eq!(w.read(|v, _| v.nav.page), 2);
    w.simulate_mouse_up(point(p2.x, px(180.)), MouseButton::Left);
    w.draw();
    assert!(w.read(|v, _| v.indicator_owner.is_none() && v.session.borrow().status.is_none()));
    advance_frame(&mut app, &mut w, Duration::from_millis(300));
    assert_eq!(w.read(|v, _| v.root_indicator.alpha(2)), 1.);
    assert_eq!(deliver_frame(&mut app, &w), 0);
}
#[test]
fn actual_root_indicator_has_all_source_pages_and_preserves_true_opacity_fade() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(1));
    assert_eq!(w.read(|v, _| v.root_indicator.opacity()), 0.);
    w.update(|v, w, cx| {
        let apps = (0..260)
            .map(|n| CatalogApp {
                id: format!("app{n:02}"),
                name: format!("Application {n:02}"),
                categories: vec!["Utility".into()],
                ..Default::default()
            })
            .collect();
        v.session.borrow_mut().model.reconcile(apps);
        v.reconcile_after_model_change(w, cx);
    });
    w.draw();
    let g = w.read(|v, _| v.painted_root_indicator.unwrap());
    assert_eq!(g.count, 11);
    advance_frame(&mut app, &mut w, Duration::from_millis(100));
    assert_eq!(w.read(|v, _| v.root_indicator.opacity()), 0.875);
    advance_frame(&mut app, &mut w, Duration::from_millis(100));
    assert_eq!(w.read(|v, _| v.root_indicator.opacity()), 1.);
    assert_eq!(deliver_frame(&mut app, &w), 0);
    let p = point_for_box(g.dot_rect(10));
    click(&mut w, f32::from(p.x), f32::from(p.y), MouseButton::Left);
    assert_eq!(w.read(|v, _| v.nav.page), 10);
}
#[test]
fn actual_folder_indicator_drag_owns_release_and_alpha() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(35));
    w.update(|v, _, cx| {
        let mut s = v.session.borrow_mut();
        let id = s.model.merge_named("app01", "app00", "Group").unwrap();
        for i in 2..25 {
            assert!(s.model.move_to_folder(&format!("app{i:02}"), &id));
        }
        cx.notify();
    });
    w.draw();
    let id = ids(&w)[0].clone();
    let icon = painted_icon(&w, &id);
    click(
        &mut w,
        f32::from(icon.x),
        f32::from(icon.y),
        MouseButton::Left,
    );
    advance_frame(&mut app, &mut w, folder::OPEN_DURATION);
    let g = w.read(|v, _| v.painted_folder_indicator.unwrap());
    assert_eq!(g.count, 3);
    let p1 = point_for_box(g.dot_rect(1));
    let p2 = point_for_box(g.dot_rect(2));
    w.simulate_mouse_move(p1);
    w.draw();
    w.simulate_mouse_down(p1, MouseButton::Left);
    w.draw();
    assert!(
        w.read(|v, _| v.folder_page == 1
            && v.indicator_owner == Some(IndicatorOwner::Folder(id.clone())))
    );
    advance_frame(&mut app, &mut w, Duration::from_millis(80));
    assert_eq!(w.read(|v, _| v.folder_indicator.alpha(1)), 0.75);
    let release = point(p2.x, px(5.));
    drag_move(&mut w, release);
    assert_eq!(w.read(|v, _| v.folder_page), 2);
    w.simulate_mouse_up(release, MouseButton::Left);
    w.draw();
    assert!(w.read(|v, _| v.folder.as_deref() == Some(&id)
        && v.indicator_owner.is_none()
        && v.session.borrow().status.is_none()));
    advance_frame(&mut app, &mut w, Duration::from_millis(300));
    assert_eq!(w.read(|v, _| v.folder_indicator.alpha(2)), 1.);
    assert_eq!(deliver_frame(&mut app, &w), 0);
}
#[test]
fn actual_created_folder_preview_pulse_has_source_frames_and_stops() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, None);
    let from = painted_icon(&w, "beta");
    let target = painted_icon(&w, "alpha");
    begin_drag(&mut w, from, target);
    w.simulate_mouse_up(target, MouseButton::Left);
    w.draw();
    let id = w.read(|v, _| {
        v.session
            .borrow()
            .model
            .ordered_rows()
            .into_iter()
            .find(|r| {
                r.children.iter().map(|c| c.id.as_str()).collect::<Vec<_>>() == ["alpha", "beta"]
            })
            .unwrap()
            .id
    });
    assert!((w.read(|v, _| v.painted_previews[&id].scale) - 0.6).abs() < 1e-9);
    advance_frame(&mut app, &mut w, cell_motion::CREATED_DURATION / 2);
    assert!(w.read(|v, _| v.painted_previews[&id].scale > 1.));
    advance_frame(&mut app, &mut w, cell_motion::CREATED_DURATION / 2);
    assert!(w.read(|v, _| !v.painted_previews.contains_key(&id) && v.folder_pulses.is_empty()));
    assert_eq!(deliver_frame(&mut app, &w), 0);
}
#[test]
fn actual_add_to_existing_folder_pulses_only_new_thumbnail() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, None);
    let from = painted_icon(&w, "alpha");
    let target = painted_icon(&w, "folder:1");
    begin_drag(&mut w, from, target);
    w.simulate_mouse_up(target, MouseButton::Left);
    w.draw();
    let id = "folder:1";
    assert_eq!(w.read(|v, _| v.painted_previews[id].added), Some((2, 0.)));
    advance_frame(&mut app, &mut w, cell_motion::ADDED_DURATION / 2);
    let mid = w.read(|v, _| v.painted_previews[id]);
    assert_eq!(mid.added, Some((2, 0.5)));
    assert!((mid.scale - 1.12).abs() < 1e-9);
    advance_frame(&mut app, &mut w, cell_motion::ADDED_DURATION / 2);
    assert!(w.read(|v, _| v.folder_pulses.is_empty()));
    assert_eq!(deliver_frame(&mut app, &w), 0);
}
#[test]
fn actual_reordered_cells_spring_from_painted_slots_and_click_tracks_moving_identity() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(35));
    let old = w.read(|v, _| {
        v.painted_cells
            .iter()
            .find(|c| c.id == "app01")
            .unwrap()
            .slot
    });
    let m = Metrics::classic(800, 500);
    let r = m.cell_rect(2);
    let target = point(px((r.x + r.w / 2) as f32), px((r.bottom() - 2) as f32));
    let from = painted_icon(&w, "app00");
    begin_drag(&mut w, from, target);
    app.advance_clock(Duration::from_millis(450));
    w.draw();
    assert_eq!(&ids(&w)[..3], ["app01", "app02", "app00"]);
    let (start, base) = w.read(|v, _| {
        let c = v.painted_cells.iter().find(|c| c.id == "app01").unwrap();
        (c.slot, c.base_slot)
    });
    assert!(
        (start.x - old.x).abs() < 0.01 && base.x < start.x,
        "first rendered spring frame retains prior painted position"
    );
    assert!(w.read(|v, _| !v.cell_springs.is_empty()));
    w.simulate_mouse_up(target, MouseButton::Left);
    w.draw();
    assert!(w.read(|v, _| v.drag.is_none()));
    advance_frame(&mut app, &mut w, Duration::from_millis(100));
    let moved = w.read(|v, _| {
        v.painted_cells
            .iter()
            .find(|c| c.id == "app01")
            .unwrap()
            .slot
    });
    assert!(base.x < moved.x && moved.x < start.x);
    let p = painted_icon(&w, "app01");
    click(&mut w, f32::from(p.x), f32::from(p.y), MouseButton::Left);
    assert!(w.read(|v, _| {
        v.session
            .borrow()
            .status
            .as_ref()
            .unwrap()
            .contains("Application 01")
    }));
    advance_frame(&mut app, &mut w, Duration::from_millis(500));
    let settled = w.read(|v, _| {
        v.painted_cells
            .iter()
            .find(|c| c.id == "app01")
            .unwrap()
            .slot
    });
    assert_eq!(settled, base);
    assert!(w.read(|v, _| v.cell_springs.is_empty()));
    assert_eq!(deliver_frame(&mut app, &w), 0);
}
#[test]
fn actual_folder_reorder_springs_and_cancel_does_not_leave_ghost_positions() {
    let (mut app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(15));
    w.update(|v, _, cx| {
        let mut s = v.session.borrow_mut();
        let id = s.model.merge_named("app01", "app00", "Group").unwrap();
        for i in 2..8 {
            assert!(s.model.move_to_folder(&format!("app{i:02}"), &id));
        }
        cx.notify();
    });
    w.draw();
    let id = ids(&w)[0].clone();
    let icon = painted_icon(&w, &id);
    click(
        &mut w,
        f32::from(icon.x),
        f32::from(icon.y),
        MouseButton::Left,
    );
    advance_frame(&mut app, &mut w, folder::OPEN_DURATION);
    let initial = w.read(|v, _| v.session.borrow().model.layout().clone());
    let old = w.read(|v, _| {
        v.painted_cells
            .iter()
            .find(|c| c.id == "app01")
            .unwrap()
            .slot
    });
    let from = painted_icon(&w, "app00");
    let target = painted_icon(&w, "app02");
    begin_drag(&mut w, from, target);
    app.advance_clock(Duration::from_millis(450));
    w.draw();
    assert!(w.read(|v, _| !v.cell_springs.is_empty()));
    let c = w.read(|v, _| {
        let c = v.painted_cells.iter().find(|c| c.id == "app01").unwrap();
        (c.slot, c.base_slot)
    });
    assert_eq!(c.0, old);
    assert_ne!(c.0, c.1);
    w.simulate_keystroke("escape");
    w.draw();
    assert_eq!(
        w.read(|v, _| v.session.borrow().model.layout().clone()),
        initial
    );
    assert!(w.read(|v, _| v.cell_springs.is_empty()
        && v.pending_cell_moves.is_empty()
        && v.drag.is_none()));
    let c = w.read(|v, _| {
        let c = v.painted_cells.iter().find(|c| c.id == "app01").unwrap();
        (c.slot, c.base_slot)
    });
    assert_eq!(c.0, c.1);
}
#[test]
fn actual_new_mark_uses_native_first_line_and_fullscreen_wraps_two_lines() {
    let (_app, mut w) = fixture(Variant::FullScreen, 1200, 720, true, Some(1));
    w.update(|v, w, cx| {
        v.session.borrow_mut().model.reconcile(vec![
            CatalogApp {
                id: "app00".into(),
                name: "Application 00".into(),
                categories: vec!["Utility".into()],
                ..Default::default()
            },
            CatalogApp {
                id: "new-label".into(),
                name: "A sufficiently long application title that should span two painted rows"
                    .into(),
                categories: vec!["Utility".into()],
                ..Default::default()
            },
        ]);
        v.reconcile_after_model_change(w, cx);
    });
    w.draw();
    let (marker, line, label_width, line_count) =
        w.read(|v, _| v.painted_marks.borrow()["new-label"]);
    assert_eq!(line_count, 2);
    assert!(line.w > 0. && line.w <= label_width + 1.);
    let m = Metrics::fullscreen(1200, 720, Margins::default());
    assert_eq!(label_width, (m.selection_width - m.cell_spacing) as f64);
    assert_eq!(
        marker,
        cell_motion::mark_rect(
            m.selection_width as f64,
            label_width,
            (m.cell_padding_v.max(0) + m.icon_size + m.cell_spacing) as f64,
            line.w,
            line.y,
            line.h,
            m.icon_size as f64,
            m.cell_spacing as f64
        )
    );
    assert!(w.read(|v, _| !v.painted_marks.borrow().contains_key("app00")));
}
#[test]
fn semantic_indicator_selection_never_steals_a_real_pointer_owner_or_uses_stale_page() {
    let (_app, mut w) = fixture(Variant::Classic, 800, 500, true, Some(60));
    let g = w.read(|v, _| v.painted_root_indicator.unwrap());
    let p1 = point_for_box(g.dot_rect(1));
    w.simulate_mouse_move(p1);
    w.draw();
    w.simulate_mouse_down(p1, MouseButton::Left);
    w.draw();
    assert!(w.read(|v, _| v.nav.page == 1 && v.indicator_owner == Some(IndicatorOwner::Root)));
    // The handler registered on the actual accessible node delegates here.
    // Test the boundary with a mounted real window; do not claim a native
    // AT-SPI message was dispatched by GPUI's private test transport.
    w.update(|v, w, cx| v.semantic_indicator_pick(IndicatorOwner::Root, 2, w, cx));
    w.draw();
    assert_eq!(w.read(|v, _| v.nav.page), 1);
    w.simulate_mouse_up(p1, MouseButton::Left);
    w.draw();
    w.update(|v, w, cx| v.semantic_indicator_pick(IndicatorOwner::Root, 2, w, cx));
    w.draw();
    assert!(w.read(|v, _| v.nav.page == 2 && v.indicator_owner.is_none()));
    w.update(|v, w, cx| v.semantic_indicator_pick(IndicatorOwner::Root, 99, w, cx));
    w.draw();
    assert_eq!(w.read(|v, _| v.nav.page), 2);
}
#[gpui::test]
fn actual_accessibility_tree_exposes_selected_and_click_on_visible_indicator_nodes(
    cx: &mut gpui::TestAppContext,
) {
    let (tx, _) = async_channel::unbounded();
    let mut session = Session::new(Variant::Classic, true, true, tx).unwrap();
    let mut model = Model::new(Layout::default());
    model.reconcile(
        (0..60)
            .map(|n| CatalogApp {
                id: format!("app{n:02}"),
                name: format!("Application {n:02}"),
                categories: vec!["Utility".into()],
                ..Default::default()
            })
            .collect(),
    );
    session.model = model;
    let session = Rc::new(RefCell::new(session));
    let owned = session.clone();
    cx.update(|cx| {
        lawn_toolkit::ui::init(cx);
        let mut visibility = Visibility::default();
        assert_eq!(visibility.request(Request::Show), Change::Open(1));
        assert!(visibility.complete(1, true));
        cx.set_global(Owner {
            session: owned,
            visibility,
            window: None,
            pending: None,
        });
    });
    let handle = cx.open_window(size(px(800.), px(500.)), move |w, cx| {
        Launcher::new(session, 1, w, cx)
    });
    let root = handle.root(cx).unwrap();
    let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_accessibility_activation();
    let tree = visual.update(|w, cx| {
        w.refresh();
        w.draw(cx).clear(cx);
        assert!(w.is_a11y_active());
        w.debug_a11y_tree_json()
            .expect("active GPUI native a11y tree")
    });
    // GPUI's public debug schema groups each node's ARIA properties
    // in one JSON object; labels in this inert fixture contain no braces.
    let page = |n| -> String {
        let label = format!("\"label\": \"{} {}\"", tr("Page"), n);
        tree.split("\"aria\": {")
            .skip(1)
            .filter_map(|v| v.split('}').next())
            .find(|aria| aria.contains(&label))
            .expect("visible page button")
            .to_owned()
    };
    let first = page(1);
    let second = page(2);
    assert!(
        first.contains("\"selected\": true")
            && first.contains("\"Click\"")
            && first.contains("\"Button\"")
    );
    assert!(second.contains("\"selected\": false") && second.contains("\"Click\""));
    let selected_tree = visual.update(|w, cx| {
        root.update(cx, |v, cx| {
            v.semantic_indicator_pick(IndicatorOwner::Root, 2, w, cx)
        });
        w.refresh();
        w.draw(cx).clear(cx);
        w.debug_a11y_tree_json().unwrap()
    });
    let node = |json: &str, n: usize| -> String {
        let label = format!("\"label\": \"{} {}\"", tr("Page"), n);
        json.split("\"aria\": {")
            .skip(1)
            .filter_map(|v| v.split('}').next())
            .find(|aria| aria.contains(&label))
            .expect("actual visible accessible page")
            .to_owned()
    };
    assert!(node(&selected_tree, 3).contains("\"selected\": true"));
    assert!(node(&selected_tree, 1).contains("\"selected\": false"));
    let id = visual.update(|w, cx| {
        root.update(cx, |v, cx| {
            let id = {
                let mut s = v.session.borrow_mut();
                let id = s.model.merge_named("app01", "app00", "Group").unwrap();
                for i in 2..25 {
                    assert!(s.model.move_to_folder(&format!("app{i:02}"), &id));
                }
                id
            };
            v.reconcile_after_model_change(w, cx);
            v.open_folder(&id, cx.background_executor().now());
            cx.notify();
            id
        })
    });
    visual.executor().advance_clock(folder::OPEN_DURATION);
    let folder_tree = visual.update(|w, cx| {
        w.refresh();
        w.draw(cx).clear(cx);
        w.debug_a11y_tree_json().unwrap()
    });
    let first_label = format!("\"label\": \"{} 1\"", tr("Page"));
    assert_eq!(
        folder_tree.matches(&first_label).count(),
        1,
        "modal folder exposes one semantic indicator, not background root"
    );
    assert!(node(&folder_tree, 1).contains("\"selected\": true"));
    let current = visual.update(|w, cx| {
        root.update(cx, |v, cx| {
            let root_page = v.nav.page;
            v.semantic_indicator_pick(IndicatorOwner::Root, 0, w, cx);
            assert_eq!(v.nav.page, root_page);
            v.semantic_indicator_pick(IndicatorOwner::Folder("folder:999".into()), 2, w, cx);
            assert_eq!(v.folder_page, 0);
            v.semantic_indicator_pick(IndicatorOwner::Folder(id), 2, w, cx);
            v.folder_page
        })
    });
    assert_eq!(current, 2);
    let folder_selected = visual.update(|w, cx| {
        w.refresh();
        w.draw(cx).clear(cx);
        w.debug_a11y_tree_json().unwrap()
    });
    assert!(node(&folder_selected, 3).contains("\"selected\": true"));
}

// Read actual debug-selector bounds from the rendered frame; no private
// geometry witness field or substitute layout is involved.
#[cfg(debug_assertions)]
#[gpui::test]
fn actual_classic_empty_favorites_uses_source_geometry_and_short_grid_rule(
    cx: &mut gpui::TestAppContext,
) {
    let (tx, _) = async_channel::unbounded();
    let mut session = Session::new(Variant::Classic, true, true, tx).unwrap();
    assert!(session.model.set_favorite("alpha", false));
    let session = Rc::new(RefCell::new(session));
    let owned = session.clone();
    cx.update(|cx| {
        lawn_toolkit::ui::init(cx);
        let mut visibility = Visibility::default();
        assert_eq!(visibility.request(Request::Show), Change::Open(1));
        assert!(visibility.complete(1, true));
        cx.set_global(Owner {
            session: owned,
            visibility,
            window: None,
            pending: None,
        });
    });
    let handle = cx.open_window(size(px(800.), px(500.)), move |w, cx| {
        Launcher::new(session, 1, w, cx)
    });
    let root = handle.root(cx).unwrap();
    let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
    let draw = |visual: &mut gpui::VisualTestContext| {
        visual.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        });
    };
    draw(&mut visual);
    assert!(visual.debug_bounds("empty-favorites-title").is_none());
    let m = Metrics::classic(800, 500);
    let favorites_button = point(px((m.sidebar.x + 50) as f32), px((m.sidebar.y + 17) as f32));
    visual.simulate_mouse_move(favorites_button, None, Default::default());
    draw(&mut visual);
    visual.simulate_click(favorites_button, Default::default());
    draw(&mut visual);
    assert!(
        visual.update(|_, cx| { root.read(cx).session.borrow().model.category() == FAVORITES })
    );

    for (width, height, expect_star) in [
        (800, 500, true),
        (390, 360, true),
        (240, 360, true),
        (390, 145, false),
    ] {
        visual.simulate_resize(size(px(width as f32), px(height as f32)));
        draw(&mut visual);
        let grid = Metrics::classic(width, height).grid_area;
        let title = visual
            .debug_bounds("empty-favorites-title")
            .expect("actual empty Favorites title");
        let hint = visual
            .debug_bounds("empty-favorites-hint")
            .expect("actual empty Favorites hint");
        let star = visual.debug_bounds("empty-favorites-star");
        let text_width = (grid.w - 16).clamp(1, 340);
        let text_x = grid.x + (f64::from(grid.w - text_width) / 2.).round() as i32;
        assert_eq!(title.size.width, px(text_width as f32));
        assert_eq!(hint.size.width, title.size.width);
        assert_eq!(title.origin.x, px(text_x as f32));
        assert_eq!(hint.origin.x, title.origin.x);
        assert!(title.size.height > px(0.));
        assert!(hint.size.height > px(0.));
        assert_eq!(hint.origin.y, title.origin.y + title.size.height + px(5.));
        assert_eq!(star.is_some(), expect_star);
        assert_eq!(
            star.is_some(),
            px(grid.h as f32) >= title.size.height + hint.size.height + px(60.)
        );
        let top = if let Some(star) = star {
            assert_eq!(star.size, size(px(28.), px(28.)));
            assert_eq!(
                star.origin.x,
                px((grid.x + (f64::from(grid.w - 28) / 2.).round() as i32) as f32)
            );
            assert_eq!(title.origin.y, star.origin.y + px(39.));
            star.origin.y
        } else {
            title.origin.y
        };
        let block_height = hint.origin.y + hint.size.height - top;
        let expected_y = grid.y as f32
            + ((grid.h as f32 - f32::from(block_height)) / 2.)
                .round()
                .max(0.);
        assert_eq!(top, px(expected_y));
    }

    // A real compact picker switch to All removes the empty-state widget;
    // searching for an absent app must also retain the generic Not found path.
    visual.simulate_resize(size(px(390.), px(360.)));
    visual.simulate_keystrokes("f4 down enter");
    draw(&mut visual);
    assert!(visual.update(|_, cx| root.read(cx).session.borrow().model.category() == ALL));
    assert!(visual.debug_bounds("empty-favorites-title").is_none());
    visual.simulate_input("absent-app");
    visual.simulate_keystrokes("down");
    draw(&mut visual);
    assert!(visual.update(|_, cx| root.read(cx).session.borrow().rows().is_empty()));
    for selector in [
        "empty-favorites-star",
        "empty-favorites-title",
        "empty-favorites-hint",
    ] {
        assert!(visual.debug_bounds(selector).is_none());
    }
}
