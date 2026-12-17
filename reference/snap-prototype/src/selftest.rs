//! `--selftest`: run the real overlay and the real worker/detector over a grid of
//! points without touching the mouse, and compare overlay-on results with
//! overlay-off results. Prints only process names, control types, counts, rects and
//! timings; never window titles, element names, text or pixels.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

use crate::capture::capture_screen;
use crate::detect::{Detection, process_name, rect_from, virtual_desktop};
use crate::geom::{Rect, Source};
use crate::overlay::{Overlay, timed};
use crate::worker::{self, Worker};
use crate::{capture_after_hide, mark_overlay_shown};

const COLS: i32 = 6;
const ROWS: i32 = 4;
const PREWARM_BUDGET: Duration = Duration::from_secs(3);
const PASS_BUDGET: Duration = Duration::from_secs(5);
/// Give Chromium/Electron a moment to build trees after pre-warming.
const SETTLE: Duration = Duration::from_millis(500);

pub fn run() -> i32 {
    let t0 = Instant::now();
    let mut overlay = match Overlay::create() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("selftest: cannot create overlay: {e}");
            return 1;
        }
    };
    let worker = Worker::start(overlay.hwnd);
    let monitors = monitor_rects();
    let desk = virtual_desktop();
    let points = grid(&monitors);
    println!("snap-prototype self-test");
    println!(
        "monitors {}: {}; virtual desktop {:?}; {} points ({}x{} per monitor)",
        monitors.len(),
        monitors.iter().map(|m| format!("{}x{}@({},{})", m.width(), m.height(), m.left, m.top)).collect::<Vec<_>>().join(", "),
        (desk.left, desk.top, desk.right, desk.bottom),
        points.len(),
        COLS,
        ROWS
    );
    println!("overlay WDA_EXCLUDEFROMCAPTURE: {}", if overlay.excluded_from_capture { "ok" } else { "FAILED" });

    worker.request_prewarm();
    let warm_deadline = Instant::now() + PREWARM_BUDGET;
    let warmed = pump_until(&worker, warm_deadline, |m, _| (m.message == worker::WM_APP_WARMED).then_some((m.wParam.0, m.lParam.0)));
    match warmed {
        Some((n, ms)) => println!("pre-warm: {n} windows in {ms} ms"),
        None => println!("pre-warm: not finished within {} s (continuing)", PREWARM_BUDGET.as_secs()),
    }
    pump_until(&worker, Instant::now() + SETTLE, |_, _| None::<()>);

    // Capture-exclusion check region: centre of the primary monitor.
    let primary = monitors.iter().copied().find(|m| m.contains(0, 0)).unwrap_or(desk);
    let (cx, cy) = (primary.left + primary.width() / 2, primary.top + primary.height() / 2);
    let probe = Rect::new(cx - 120, cy - 120, cx + 120, cy + 120);

    let off1 = pass(&worker, &mut overlay, &points, false);
    let base1 = capture_screen(probe).ok();
    let base2 = capture_screen(probe).ok();

    let shown_at = Instant::now();
    if let Err(e) = overlay.show() {
        eprintln!("selftest: cannot show overlay: {e}");
        return 1;
    }
    mark_overlay_shown(true);
    pump_until(&worker, Instant::now() + Duration::from_millis(100), |_, _| None::<()>);
    let on = pass(&worker, &mut overlay, &points, true);
    // Control: the overlay really is the topmost window at these points, i.e. a
    // hit test that does not skip transparent windows would land on it.
    let mut covered = 0;
    let mut above: BTreeMap<String, usize> = BTreeMap::new();
    for &(x, y) in &points {
        let h = unsafe { ChildWindowFromPointEx(GetDesktopWindow(), POINT { x, y }, CWP_SKIPINVISIBLE) };
        if h == overlay.hwnd {
            covered += 1;
        } else {
            let mut pid = 0;
            let topmost = unsafe {
                GetWindowThreadProcessId(h, Some(&mut pid));
                GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0
            };
            let key = format!("{}{}", process_name(pid), if topmost { " (topmost)" } else { "" });
            *above.entry(key).or_default() += 1;
        }
    }
    let _ = overlay.set_highlight(None);
    flush();
    let while_shown = capture_screen(probe).ok();
    // Control: without the capture exclusion, does BitBlt pick the overlay up?
    let control = if overlay.set_capture_exclusion(false) {
        flush();
        let c = capture_screen(probe).ok();
        overlay.set_capture_exclusion(true);
        flush();
        c
    } else {
        None
    };
    overlay.hide(); // the commit path: hide, flush, copy
    mark_overlay_shown(false);
    let after_hide = capture_after_hide(probe).ok();
    let visible = shown_at.elapsed();

    let off2 = pass(&worker, &mut overlay, &points, false);

    report(&points, &off1, &on, &off2);
    let share = |a: &Option<crate::capture::Pixels>, b: &Option<crate::capture::Pixels>| match (a, b) {
        (Some(a), Some(b)) => format!("{:.1}%", 100.0 * a.same_share(b)),
        _ => "capture failed".into(),
    };
    println!();
    println!(
        "overlay visible {:.1} s; paint per selection change: median {:.2} ms, max {:.2} ms ({} paints)",
        visible.as_secs_f64(),
        pct(&on.paint_ms, 50.0),
        pct(&on.paint_ms, 100.0),
        on.paint_ms.len()
    );
    // The reference is the commit-path capture (overlay hidden, taken last), so the
    // shown/control captures are compared with one taken ~100 ms later instead of
    // seconds earlier; screen content the user changes meanwhile would otherwise
    // read as a failure. The pre-show baseline line shows that drift.
    println!("capture check, 240x240 px at primary centre, identical pixels vs the commit-path capture (overlay hidden):");
    println!(
        "  overlay shown, WDA_EXCLUDEFROMCAPTURE on: {}; overlay shown, exclusion off (control): {}; \
         pre-show baseline (drift): {}; baseline repeat: {}",
        share(&after_hide, &while_shown),
        share(&after_hide, &control),
        share(&after_hide, &base1),
        share(&base1, &base2)
    );
    println!(
        "control: overlay was the topmost window (ignoring click-through) at {covered}/{} points; above it elsewhere: {:?}",
        points.len(),
        above
    );
    println!("total {:.1} s", t0.elapsed().as_secs_f64());
    0
}

struct Pass {
    results: Vec<Option<Detection>>,
    paint_ms: Vec<f64>,
    elapsed: Duration,
}

fn pass(worker: &Worker, overlay: &mut Overlay, points: &[(i32, i32)], paint: bool) -> Pass {
    let start = Instant::now();
    let deadline = start + PASS_BUDGET;
    let mut results: Vec<Option<Detection>> = (0..points.len()).map(|_| None).collect();
    let mut paint_ms = Vec::new();
    for (i, &(x, y)) in points.iter().enumerate() {
        if Instant::now() >= deadline {
            break;
        }
        worker.submit(x, y);
        // Wait for the final (full-chain) result for this point. Leaf-only results
        // and late answers for earlier points are dropped.
        let got = pump_until(worker, deadline + Duration::from_secs(1), |_, d| d.filter(|d| (d.x, d.y) == (x, y) && d.is_final));
        let Some(got) = got else { break };
        if paint {
            let text = got.levels.first().map(|l| format!("{} x {}   {}   {:.1} ms   {}", l.rect.width(), l.rect.height(), l.kind, got.uia_ms, l.source.label()));
            let ((), ms) = timed(|| {
                let _ = overlay.set_highlight(got.levels.first().map(|l| l.rect).zip(text.as_deref()));
            });
            paint_ms.push(ms);
        }
        results[i] = Some(got);
    }
    Pass { results, paint_ms, elapsed: start.elapsed() }
}

/// Pump this thread's messages until `f` returns Some or the deadline passes.
/// Worker results are unboxed here and handed to `f`; other messages `f` does not
/// claim are dispatched normally.
fn pump_until<T>(worker: &Worker, deadline: Instant, mut f: impl FnMut(&MSG, Option<Detection>) -> Option<T>) -> Option<T> {
    let mut msg = MSG::default();
    loop {
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == worker::WM_APP_RESULT {
                    // The message is only a wake-up; results come from the channel.
                    // Unclaimed ones are dropped.
                    for d in worker.results() {
                        if let Some(v) = f(&msg, Some(d)) {
                            return Some(v);
                        }
                    }
                    continue;
                }
                if let Some(v) = f(&msg, None) {
                    return Some(v);
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let now = Instant::now();
        if now >= deadline {
            return None;
        }
        let wait = (deadline - now).min(Duration::from_millis(20)).as_millis() as u32;
        unsafe {
            MsgWaitForMultipleObjects(None, false, wait, QS_ALLINPUT);
        }
    }
}

fn flush() {
    unsafe {
        let _ = DwmFlush();
    }
}

fn monitor_rects() -> Vec<Rect> {
    unsafe extern "system" fn cb(_: HMONITOR, _: HDC, r: *mut RECT, l: LPARAM) -> BOOL {
        let out = unsafe { &mut *(l.0 as *mut Vec<Rect>) };
        out.push(rect_from(unsafe { *r }));
        true.into()
    }
    let mut out: Vec<Rect> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut out as *mut Vec<Rect> as isize));
    }
    out.sort_by_key(|r| (r.top, r.left));
    out
}

fn grid(monitors: &[Rect]) -> Vec<(i32, i32)> {
    // Interleaved across monitors, so a pass cut short by its time budget still
    // samples every monitor.
    let mut pts = Vec::new();
    for j in 0..ROWS {
        for i in 0..COLS {
            for m in monitors {
                pts.push((m.left + (2 * i + 1) * m.width() / (2 * COLS), m.top + (2 * j + 1) * m.height() / (2 * ROWS)));
            }
        }
    }
    pts
}

type Sig = Option<(Source, Rect, &'static str)>;

fn sig(d: &Detection) -> (Sig, bool) {
    (d.levels.first().map(|l| (l.source, l.rect, l.kind)), d.hit_overlay)
}

fn pct(v: &[f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let idx = ((p / 100.0) * (s.len() - 1) as f64).round() as usize;
    s[idx.min(s.len() - 1)]
}

#[derive(Default)]
struct Row {
    pts: usize,
    src: [usize; 5], // uia, child, window, work area or screen, none (overlay-on pass)
    on_total: Vec<f64>,
    on_leaf: Vec<f64>,
    on_uia: Vec<f64>,
    off_total: Vec<f64>,
    on_eq_off1: (usize, usize),
    off2_eq_off1: (usize, usize),
    on_eq_either: (usize, usize),
    uia_failed: usize,
    overlay_hits: usize,
}

fn report(points: &[(i32, i32)], off1: &Pass, on: &Pass, off2: &Pass) {
    for (name, p) in [("off-1", off1), ("on", on), ("off-2", off2)] {
        let n = p.results.iter().flatten().count();
        println!("pass {name:<5}: {n}/{} points in {:.2} s", points.len(), p.elapsed.as_secs_f64());
    }
    let mut rows: BTreeMap<String, Row> = BTreeMap::new();
    let mut hits = Vec::new();
    for i in 0..points.len() {
        let (a, b, c) = (&off1.results[i], &on.results[i], &off2.results[i]);
        let Some(any) = a.as_ref().or(b.as_ref()).or(c.as_ref()) else { continue };
        let name = any.process.clone();
        for key in [name.clone(), "ALL".to_string()] {
            let row = rows.entry(key).or_default();
            row.pts += 1;
            if let Some(b) = b {
                let k = match b.levels.first().map(|l| l.source) {
                    Some(Source::Uia) => 0,
                    Some(Source::ChildWindow) => 1,
                    Some(Source::TopWindow) => 2,
                    Some(Source::WorkArea | Source::Screen) => 3,
                    None => 4,
                };
                row.src[k] += 1;
                row.on_total.push(b.total_ms);
                row.on_uia.push(b.uia_ms);
                row.on_leaf.push(b.leaf_ms);
                row.uia_failed += b.uia_failed as usize;
                row.overlay_hits += b.hit_overlay as usize;
            }
            if let Some(a) = a {
                row.off_total.push(a.total_ms);
            }
            if let (Some(a), Some(b)) = (a, b) {
                row.on_eq_off1.1 += 1;
                row.on_eq_off1.0 += (sig(a) == sig(b)) as usize;
            }
            if let (Some(a), Some(c)) = (a, c) {
                row.off2_eq_off1.1 += 1;
                row.off2_eq_off1.0 += (sig(a) == sig(c)) as usize;
            }
            if let (Some(b), true) = (b, a.is_some() || c.is_some()) {
                row.on_eq_either.1 += 1;
                let eq = a.as_ref().is_some_and(|a| sig(a) == sig(b)) || c.as_ref().is_some_and(|c| sig(c) == sig(b));
                row.on_eq_either.0 += eq as usize;
            }
        }
        for (pass, d) in [("off-1", a), ("on", b), ("off-2", c)] {
            if let Some(d) = d.as_ref().filter(|d| d.hit_overlay) {
                hits.push(format!("  ({}, {}) {} in pass {pass}", d.x, d.y, d.process));
            }
        }
    }
    let share = |(n, d): (usize, usize)| if d == 0 { "-".to_string() } else { format!("{:.0}%", 100.0 * n as f64 / d as f64) };
    let tri = |v: &[f64]| format!("{:.1}/{:.1}/{:.1}", pct(v, 50.0), pct(v, 95.0), pct(v, 100.0));
    println!();
    println!("Per process (sources and latency are from the overlay-ON pass; ms = median/p95/max)");
    println!(
        "{:<22} {:>4}  {:>19}  {:>17}  {:>17}  {:>17}  {:>9}  {:>7}  {:>9}  {:>9}  {:>6}  {:>4}",
        "process", "pts", "uia/child/win/scr/-", "ElementFromPoint", "leaf shown", "full chain", "off chain", "on=off1", "off2=off1", "on=either", "uiaErr", "ovl"
    );
    let all = rows.remove("ALL");
    let ordered: Vec<(&str, &Row)> = rows.iter().map(|(n, r)| (n.as_str(), r)).chain(all.as_ref().map(|r| ("ALL", r))).collect();
    for (name, r) in ordered {
        println!(
            "{:<22} {:>4}  {:>19}  {:>17}  {:>17}  {:>17}  {:>9.1}  {:>7}  {:>9}  {:>9}  {:>6}  {:>4}",
            name,
            r.pts,
            format!("{}/{}/{}/{}/{}", r.src[0], r.src[1], r.src[2], r.src[3], r.src[4]),
            tri(&r.on_uia),
            tri(&r.on_leaf),
            tri(&r.on_total),
            pct(&r.off_total, 50.0),
            share(r.on_eq_off1),
            share(r.off2_eq_off1),
            share(r.on_eq_either),
            r.uia_failed,
            r.overlay_hits
        );
    }
    println!();
    if hits.is_empty() {
        println!("points that resolved to the overlay: none");
    } else {
        println!("points that resolved to the overlay ({}):", hits.len());
        for h in hits {
            println!("{h}");
        }
    }
}
