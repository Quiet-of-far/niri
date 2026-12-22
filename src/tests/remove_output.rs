use client::ClientId;
use niri_config::Config;
use smithay::backend::input::KeyState;
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
use smithay::utils::{Logical, Point};
use wayland_client::protocol::wl_pointer::ButtonState;
use wayland_client::protocol::wl_surface::WlSurface;

use super::grid_input::press_key;
use super::*;
use crate::input::resize_grab::ResizeGrab;
use crate::tests::client::LayerConfigureProps;

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;

// Two outputs side by side, with the second one focused.
fn set_up(config: Config) -> (Fixture, ClientId) {
    let mut f = Fixture::with_config(config);
    f.add_output(1, (1920, 1080));
    f.add_output(2, (1280, 720));
    f.niri_focus_output(2);
    let id = f.add_client();
    (f, id)
}

fn add_window(f: &mut Fixture, id: ClientId) -> WlSurface {
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(id);

    let window = f.client(id).window(&surface);
    window.attach_new_buffer();
    window.set_size(100, 100);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
    f.niri_complete_animations();

    surface
}

// What a window that keeps drawing does all the time.
fn draw(f: &mut Fixture, id: ClientId, surface: &WlSurface) {
    let window = f.client(id).window(surface);
    window.attach_new_buffer();
    window.commit();
    f.double_roundtrip(id);
}

fn remove_output(f: &mut Fixture, n: u8) {
    let output = f.niri_output(n);
    f.niri().remove_output(&output);
}

fn button(f: &mut Fixture, id: ClientId, button: u32, state: ButtonState) {
    let pointer = f.client(id).state.virtual_pointer();
    pointer.button(0, button, state);
    pointer.frame();
    f.double_roundtrip(id);
}

fn move_to(f: &mut Fixture, id: ClientId, n: u8, pos: (f64, f64)) {
    let output = f.niri_output(n);
    let geo = f.niri().global_space.output_geometry(&output).unwrap();
    f.niri_state()
        .move_cursor(geo.loc.to_f64() + Point::from(pos));
    f.double_roundtrip(id);
}

fn active_window_center(f: &mut Fixture) -> Point<f64, Logical> {
    let niri = f.niri();
    let output = niri.layout.active_output().unwrap();
    let geo = niri.global_space.output_geometry(output).unwrap();
    let ws = niri.layout.active_workspace().unwrap();
    let active = ws.active_window().unwrap().id();
    let (tile, pos, _) = ws
        .tiles_with_render_positions()
        .find(|(tile, _, _)| tile.window().id() == active)
        .unwrap();
    let center = tile.window_loc() + tile.window_size().downscale(2.).to_point();
    geo.loc.to_f64() + pos + center
}

// Presses the button with Mod held on the active window, at an offset from its center, and moves
// the pointer. Returns where the button was pressed.
fn grab_active_window(
    f: &mut Fixture,
    id: ClientId,
    btn: u32,
    offset: (f64, f64),
    delta: (f64, f64),
) -> Point<f64, Logical> {
    let start = active_window_center(f) + Point::from(offset);
    f.niri_state().move_cursor(start);
    press_key(f, "LWIN", KeyState::Pressed);
    button(f, id, btn, ButtonState::Pressed);
    f.niri_state().move_cursor(start + Point::from(delta));
    f.double_roundtrip(id);
    start
}

#[test]
fn set_fullscreen_on_removed_output_does_not_panic() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    f.add_output(2, (1280, 720));

    let id = f.add_client();

    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(id);

    let window = f.client(id).window(&surface);
    window.attach_new_buffer();
    window.set_size(100, 100);
    window.ack_last_and_commit();
    f.double_roundtrip(id);

    // Grab the second output's wl_output proxy on the client side.
    let wl_output = f.client(id).output("headless-2");

    // Remove the output on the niri side. Its wl_output global is disabled but not yet
    // destroyed, so the client's wl_output resource is still valid and usable.
    let output = f.niri_output(2);
    f.niri().remove_output(&output);

    // Request fullscreen on the now-removed wl_output. niri must not panic.
    let window = f.client(id).window(&surface);
    window.set_fullscreen(Some(&wl_output));
    f.double_roundtrip(id);
}

#[test]
fn resizing_goes_on_after_the_output_is_gone() {
    let (mut f, id) = set_up(Config::default());
    let surface = add_window(&mut f, id);
    // Takes on the size that niri asks for, and returns the width.
    let resize = |f: &mut Fixture| {
        // Once for the size, and once more for the one that waited for this commit.
        for _ in 0..2 {
            let window = f.client(id).window(&surface);
            let (width, height) = window.configures_received.last().unwrap().1.size;
            window.set_size(width as u16, height as u16);
            window.ack_last_and_commit();
            f.double_roundtrip(id);
        }
        let window = f.client(id).window(&surface);
        window.configures_received.last().unwrap().1.size.0
    };

    // Grab the right edge.
    let start = grab_active_window(&mut f, id, BTN_RIGHT, (40., 0.), (20., 0.));
    let pointer = f.niri().seat.get_pointer().unwrap();
    let is_resizing = || pointer.with_grab(|_, grab| grab.as_any().is::<ResizeGrab>());
    assert_eq!(is_resizing(), Some(true));
    let width = resize(&mut f);

    remove_output(&mut f, 2);
    draw(&mut f, id, &surface);
    f.niri_state().move_cursor(start + Point::from((120., 0.)));
    f.double_roundtrip(id);
    assert_eq!(is_resizing(), Some(true));
    assert_eq!(resize(&mut f), width + 100);

    button(&mut f, id, BTN_RIGHT, ButtonState::Released);
    assert!(!pointer.is_grabbed());
    draw(&mut f, id, &surface);
}

#[test]
fn moving_the_view_ends_when_the_output_is_gone() {
    for delta in [(200., 10.), (10., 200.)] {
        let (mut f, id) = set_up(Config::default());
        let surface = add_window(&mut f, id);
        grab_active_window(&mut f, id, BTN_MIDDLE, (0., 0.), delta);
        assert!(f.niri().seat.get_pointer().unwrap().is_grabbed());

        remove_output(&mut f, 2);
        draw(&mut f, id, &surface);
        move_to(&mut f, id, 1, (300., 500.));
        draw(&mut f, id, &surface);
        button(&mut f, id, BTN_MIDDLE, ButtonState::Released);
        assert!(!f.niri().seat.get_pointer().unwrap().is_grabbed());
    }
}

#[test]
fn drag_and_drop_survives_a_removed_output() {
    let (mut f, id) = set_up(Config::default());
    let surface = add_window(&mut f, id);
    let output = f.niri_output(2);
    let pos = Point::from((1279., 300.));
    f.niri().layout.dnd_update(output, pos);

    remove_output(&mut f, 2);
    f.niri_complete_animations();
    draw(&mut f, id, &surface);

    remove_output(&mut f, 1);
    f.niri_complete_animations();
    draw(&mut f, id, &surface);

    f.add_output(1, (1920, 1080));
    let output = f.niri_output(1);
    f.niri().layout.dnd_update(output, pos);
    f.niri_complete_animations();
    draw(&mut f, id, &surface);
    f.niri().layout.dnd_end();
    draw(&mut f, id, &surface);
}

#[test]
fn pressed_layer_surface_can_draw_after_its_output_is_gone() {
    let (mut f, id) = set_up(Config::default());
    f.roundtrip(id);
    let wl_output = f.client(id).output("headless-2");
    let layer = f.client(id).create_layer(Some(&wl_output), Layer::Top, "");
    let surface = layer.surface.clone();
    layer.set_configure_props(LayerConfigureProps {
        size: Some((200, 200)),
        ..Default::default()
    });
    layer.commit();
    f.roundtrip(id);
    let layer = f.client(id).layer(&surface);
    layer.attach_new_buffer();
    layer.set_size(200, 200);
    layer.ack_last_and_commit();
    f.double_roundtrip(id);

    move_to(&mut f, id, 2, (640., 360.));
    let pointer = f.niri().seat.get_pointer().unwrap();
    assert!(pointer.current_focus().is_some());
    button(&mut f, id, BTN_LEFT, ButtonState::Pressed);
    assert!(pointer.is_grabbed());

    remove_output(&mut f, 2);
    let layer = f.client(id).layer(&surface);
    layer.attach_new_buffer();
    layer.commit();
    f.double_roundtrip(id);
    move_to(&mut f, id, 1, (300., 500.));
    button(&mut f, id, BTN_LEFT, ButtonState::Released);
    assert!(!pointer.is_grabbed());
}
