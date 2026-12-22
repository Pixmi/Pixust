//! Opt-in measurements: set `PIXUST_PERF=1` and the editor appends render
//! counts and canvas paint times to `%TEMP%\pixust-perf.txt` every 120
//! canvas frames and after each pause of half a second. Off, each hook is
//! one check of a flag.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    io::Write,
    sync::OnceLock,
    time::{Duration, Instant},
};

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PIXUST_PERF").is_some())
}

#[derive(Default)]
struct Stats {
    renders: BTreeMap<&'static str, u32>,
    paints: Vec<Duration>,
    last: Option<Instant>,
}

thread_local! {
    static STATS: RefCell<Stats> = RefCell::default();
}

/// Count one render of the view `name`.
pub fn render(name: &'static str) {
    if enabled() {
        STATS.with(|s| *s.borrow_mut().renders.entry(name).or_default() += 1);
    }
}

/// Time a canvas paint.
pub fn paint<R>(f: impl FnOnce() -> R) -> R {
    if !enabled() {
        return f();
    }
    let t = Instant::now();
    // A pause ends a batch, so batches follow what the user did.
    STATS.with(|s| {
        let mut s = s.borrow_mut();
        if s.last.is_some_and(|l| l.elapsed() > Duration::from_millis(500)) && !s.paints.is_empty() {
            flush(&mut s);
        }
    });
    let r = f();
    let d = t.elapsed();
    STATS.with(|s| {
        let mut s = s.borrow_mut();
        s.last = Some(Instant::now());
        s.paints.push(d);
        if s.paints.len() >= 120 {
            flush(&mut s);
        }
    });
    r
}

fn flush(s: &mut Stats) {
    let mut p = std::mem::take(&mut s.paints);
    p.sort();
    let avg = p.iter().sum::<Duration>() / p.len() as u32;
    let line = format!(
        "paint n={} avg={:.3}ms p50={:.3}ms max={:.3}ms renders={:?}\n",
        p.len(),
        avg.as_secs_f64() * 1e3,
        p[p.len() / 2].as_secs_f64() * 1e3,
        p[p.len() - 1].as_secs_f64() * 1e3,
        s.renders,
    );
    s.renders.clear();
    if let Ok(mut f) =
        std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("pixust-perf.txt"))
    {
        let _ = f.write_all(line.as_bytes());
    }
}
