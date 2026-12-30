//! Windows-only integration probe. No shortcuts, clipboard, user settings, or desktop images.
#![allow(dead_code, unused_imports)]
#[path = "../../../crates/fb-ui/src/island.rs"]
mod island;
#[path = "../../../crates/fb-ui/src/island_motion.rs"]
mod island_motion;

use fb_core::{IslandPlacementMode, PlacementResolver};
use island::{IslandOverlayState, IslandSurface, RuneIslandSurface};
use island_motion::Face;
use rune::{
    App, AppSpec, KeyPolicy, OverlayInput, OverlayOptions, OverlaySpec, PointerButton,
    PointerInput, Tx, el,
};
use std::time::{Duration, Instant};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

// The probe owns exactly one overlay. Inspect only our thread's windows.
fn confirm_passive_style() {
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM},
            System::Threading::GetCurrentThreadId,
            UI::WindowsAndMessaging::{
                EnumThreadWindows, GWL_EXSTYLE, GetWindowLongW, GetWindowTextW, IsWindowVisible,
                WS_EX_NOACTIVATE,
            },
        },
        core::BOOL,
    };
    unsafe extern "system" fn inspect(hwnd: HWND, flag: LPARAM) -> BOOL {
        let mut name = [0u16; 64];
        unsafe {
            let n = GetWindowTextW(hwnd, &mut name);
            if IsWindowVisible(hwnd).as_bool()
                && n > 0
                && name[..n as usize]
                    .iter()
                    .copied()
                    .eq("floatbean-island".encode_utf16())
                && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0 != 0
            {
                *(flag.0 as *mut bool) = true;
            }
        }
        BOOL(1)
    }
    let mut found = false;
    // EnumThreadWindows executes the callback synchronously.
    unsafe {
        let _ = EnumThreadWindows(
            GetCurrentThreadId(),
            Some(inspect),
            LPARAM((&raw mut found) as isize),
        );
    }
    assert!(found, "expected WS_EX_NOACTIVATE on the island");
    println!("nonactivating=true");
}

#[derive(Default)]
struct Probe {
    started: Option<Instant>,
    window: Option<RuneIslandSurface>,
    frames: u32,
    leaving: Option<Instant>,
    reduced: bool,
    tour: Option<rune::OverlayHandle<IslandOverlayState>>,
    step: usize,
    quit: Option<rune::AppHandle<Probe>>,
}
fn poll(s: &mut Probe, _: f64, tx: &mut Tx) -> bool {
    let Some(t) = s.started else { return false };
    let now = Instant::now();
    if now < t {
        tx.wake_after(t - now);
        return false;
    }
    let mut owner = 0;
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut owner));
    }
    assert_ne!(owner, std::process::id(), "passive window took focus");
    let window = s.window.as_mut().unwrap();
    let prev = window.motion.frame;
    window.tick(now, Face::Compact, tx);
    let f = window.motion.frame;
    if prev != f {
        if s.frames == 0 {
            confirm_passive_style();
        }
        s.frames += 1;
        if now.duration_since(t) < Duration::from_millis(299) {
            assert!(f.size.0 <= Face::Hovered.size().0 && f.size.1 <= Face::Hovered.size().1);
            assert_eq!(f.opacity, 1.);
        }
        if s.reduced {
            assert!(f.size == Face::Overview.size() || f.size == Face::Compact.size());
        }
        println!(
            "{}ms {:?} {:.1} x {:.1} alpha={:.2}",
            t.elapsed().as_millis(),
            f.face,
            f.size.0,
            f.size.1,
            f.opacity
        );
    }
    if let Some(overlay) = &s.tour {
        let inset = (CANVAS.0 - Face::Overview.size().0) / 2.;
        let steps = [
            (850, 132., 93., false, "cpu"),
            (1850, 362., 93., false, "gpu"),
            (2850, 362., 93., true, "gpu-details"),
            (3550, 332., 69., false, "disk-hover"),
            (4050, 332., 69., true, "disk"),
            (4870, -10., -10., false, "leave"),
        ];
        if let Some(&(ms, x, y, click, name)) = steps.get(s.step) {
            let target = t + Duration::from_millis(ms);
            if now < target {
                tx.wake_after(target - now);
            } else {
                let x = x + inset;
                overlay.send_pointer(PointerInput::move_to(x, y));
                if click {
                    overlay.send_pointer(PointerInput::down(x, y, PointerButton::Primary));
                    overlay.send_pointer(PointerInput::up(x, y, PointerButton::Primary));
                }
                println!("{}ms visit {name}", t.elapsed().as_millis());
                s.step += 1;
                tx.request_poll();
            }
        }
    }
    if f.face == Face::Overview
        && f.opacity == 1.
        && f.size == Face::Overview.size()
        && s.leaving.is_none()
        && (s.tour.is_none() || s.step == 6)
    {
        s.leaving = Some(now);
        window.motion.hover(false, now);
        tx.request_poll();
    }
    if let Some(left) = s.leaving
        && f.face == Face::Compact
        && f.opacity == 1.
        && f.size == Face::Compact.size()
    {
        assert!(now.duration_since(left) >= Duration::from_millis(449));
        // Keep the final presented frame on screen long enough to see the
        // settled width after the undershoot, even at a low refresh rate.
        if s.tour.is_some() && now < left + Duration::from_millis(1000) {
            tx.wake_after(left + Duration::from_millis(1000) - now);
            return false;
        }
        assert!(s.frames > 2);
        println!("converged frames={} passive=true", s.frames);
        s.started = None;
        let host = s.quit.take().unwrap();
        window.hide_confirmed(move || {
            println!("hidden");
            host.quit();
        });
    }
    false
}

const CANVAS: (f32, f32) = island::ISLAND_CANVAS;
fn demo() -> IslandOverlayState {
    let mut state = IslandOverlayState::default();
    let m = &mut state.monitor;
    m.selected = [Some(0); 5];
    m.devices = std::array::from_fn(|_| vec![1, 2]);
    m.values = ["24%", "58%", "36%", "38%", "3.2M/s"].map(str::to_owned);
    m.details = ["12 cores", "18.6 / 32 GB", "3.1 / 8 GB", "38%", "11 MB/s"].map(str::to_owned);
    m.extra = ["", "", "54 °C", "C 盘可用  316 / 953 GB", "3.2 MB/s"].map(str::to_owned);
    m.memory_fraction = Some(0.58);
    m.rates = [
        ["128 MB/s", "42 MB/s"].map(str::to_owned),
        ["3.2 MB/s", "0.6 MB/s"].map(str::to_owned),
    ];
    for (i, series) in m.trends.iter_mut().enumerate() {
        for t in 0..60 {
            let x = t as f32 + i as f32 * 3.4;
            let y = 0.26
                + (x * 0.94).sin() * 0.06
                + (x * 0.4).sin() * 0.12
                + (x * 2.7).cos() * 0.05
                + (1. - (x - 52.).abs() / 3.).max(0.) * 0.46;
            let age = (59 - t) * 1000;
            series.push((age, Some(y)));
            if i >= 3 {
                m.secondary[i].push((age, Some((y * 0.38 + (x * 1.7).sin() * 0.04).max(0.))));
            }
        }
    }
    state
}

fn main() {
    let tour = std::env::args().any(|s| s == "--tour");
    let reduced = std::env::args().any(|s| s == "--reduced");
    let env = fb_win::island_environment().expect("confirmed display");
    let placement = PlacementResolver::resolve(
        IslandPlacementMode::PrimaryDisplay,
        &env.displays,
        env.pointer,
    )[0];
    let mut spec = AppSpec::new("浮豆验证", (1., 1.), Probe::default, |_, _| el());
    spec.poll = Some(poll);
    let app = App::new(spec).args(std::iter::empty()).windowless();
    let h = app.handle();
    let dismiss = h.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(10));
        dismiss.quit();
    });
    let host = h.clone();
    h.update(move |s, _| {
        s.quit = Some(host.clone());
        let overlay = host.overlay(move || {
            (
                OverlaySpec::new("floatbean-island", CANVAS, island::island_window_view)
                    .options(OverlayOptions {
                        keys: KeyPolicy::OnDemand,
                        input: OverlayInput::Regions,
                        ..Default::default()
                    })
                    .on_key(island::island_key)
                    .interactive(true),
                if tour {
                    demo()
                } else {
                    IslandOverlayState::default()
                },
            )
        });
        let mut window = RuneIslandSurface::new(overlay.clone(), placement);
        window.on_presented = Some(fb_win::prevent_island_click_activation);
        window.configure(&Default::default(), reduced, false, false);
        window.show();
        s.window = Some(window);
        s.reduced = reduced;
        if tour {
            s.tour = Some(overlay.clone());
        }
        overlay.after_presented(move |_, o, _| {
            assert!(o.is_presented());
            println!("presented reduced={reduced}");
            host.update(|s, tx| {
                let now = Instant::now()
                    + if s.tour.is_some() {
                        Duration::from_millis(300)
                    } else {
                        Duration::ZERO
                    };
                s.started = Some(now);
                s.window.as_mut().unwrap().motion.hover(true, now);
                tx.request_poll();
            });
        });
    });
    app.try_run().unwrap();
}
