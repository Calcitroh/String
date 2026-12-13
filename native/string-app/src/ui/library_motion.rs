use crate::route::Route;
use egui::{Context, Id, TextureId, cache::FramePublisher};
use std::collections::HashMap;
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};

#[derive(Clone)]
struct Page {
    route: Route,
    entered: Option<f64>,
    animate: bool,
    checked: f64,
}
#[derive(Clone, Default)]
struct Loaded {
    first_seen: HashMap<TextureId, f64>,
    next_sweep: usize,
}

fn animations_enabled() -> bool {
    let mut enabled = 1i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut enabled).cast()),
            Default::default(),
        )
        .is_err()
            || enabled != 0
    }
}

#[derive(Clone, Copy)]
pub struct Motion {
    enabled: bool,
    now: f64,
    entered: Option<f64>,
}
#[derive(Clone, Copy)]
struct Hover<const N: usize> {
    on: bool,
    at: f64,
    from: [f32; N],
}
type Timing = (f32, fn(f32) -> f32);
impl<const N: usize> Hover<N> {
    fn sample(self, now: f64, timings: &[Timing; N]) -> [f32; N] {
        let elapsed = (now - self.at) as f32;
        let target = f32::from(self.on);
        std::array::from_fn(|i| {
            let (duration, curve) = timings[i];
            egui::lerp(
                self.from[i]..=target,
                curve((elapsed / duration).clamp(0., 1.)),
            )
        })
    }
}
#[derive(Clone, Copy)]
struct Marker {
    start: f64,
    from: egui::Vec2,
    target: egui::Vec2,
}
impl Marker {
    fn position(self, now: f64) -> egui::Vec2 {
        let t = ((now - self.start) / 0.24).clamp(0., 1.) as f32;
        self.from + (self.target - self.from) * glide(t)
    }
}

impl Motion {
    /// Coordinates relative to the control so scrolling never drags the indicator behind it.
    pub fn marker(self, ctx: &Context, id: Id, target: egui::Vec2) -> egui::Vec2 {
        if !self.enabled {
            return target;
        }
        let marker = ctx.memory_mut(|m| {
            let cache = m.caches.cache::<FramePublisher<Id, Marker>>();
            let marker = match cache.get(&id).copied() {
                Some(old) if old.target == target => old,
                old => Marker {
                    start: self.now,
                    from: old.map_or(target, |m| m.position(self.now)),
                    target,
                },
            };
            cache.set(id, marker);
            marker
        });
        if marker.from == target || self.now - marker.start >= 0.24 {
            return target;
        }
        super::next_frame(ctx);
        marker.position(self.now)
    }

    pub fn for_page(ctx: &Context, route: &Route) -> Self {
        let now = ctx.time();
        ctx.data_mut(|d| {
            let page = d.get_temp_mut_or_insert_with(Id::unique("library motion"), || Page {
                route: route.clone(),
                entered: None,
                animate: animations_enabled(),
                checked: now,
            });
            // Notice a change to the Windows preference even if this page stays open.
            if &page.route != route || now - page.checked >= 1. {
                page.animate = animations_enabled();
                page.checked = now;
            }
            if &page.route != route {
                page.route = route.clone();
                page.entered = Some(now);
            }
            Self {
                enabled: page.animate,
                now,
                entered: page.entered,
            }
        })
    }

    pub fn begin_frame(ctx: &Context, route: &Route) {
        let motion = Self::for_page(ctx, route);
        ctx.data_mut(|d| d.insert_temp(Id::unique("frame motion"), motion));
    }

    pub fn current(ctx: &Context) -> Self {
        ctx.data(|d| d.get_temp(Id::unique("frame motion")))
            .unwrap_or(Self {
                enabled: false,
                now: 0.,
                entered: None,
            })
    }

    pub fn enabled(self) -> bool {
        self.enabled
    }

    /// One clock for a whole group. A long list never makes the last visible item wait longer.
    pub fn wave(self, ctx: &Context, key: Id) -> Wave {
        let age = self.age(ctx, key);
        if age < Wave::END {
            super::next_frame(ctx);
        }
        Wave(age as f32)
    }

    pub fn page_progress(self, ctx: &Context) -> f32 {
        self.entered
            .map_or(1., |at| self.progress(ctx, self.now - at, 0.42, glide))
    }

    // egui evicts absent keys after a frame. Long sessions never retain a history of visited cards.
    pub fn age(self, ctx: &Context, key: Id) -> f64 {
        if !self.enabled {
            return f64::INFINITY;
        }
        ctx.memory_mut(|m| {
            let visible = m.caches.cache::<FramePublisher<Id, f64>>();
            let start = visible.get(&key).copied().unwrap_or(self.now);
            visible.set(key, start);
            self.now - start
        })
    }
    pub fn reveal(self, ctx: &Context, tex: TextureId, duration: f64) -> f32 {
        if !self.enabled {
            return 1.;
        }
        let slot = Id::unique("loaded library covers");
        let start = ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<Loaded>(slot)
                .first_seen
                .get(&tex)
                .copied()
        });
        let start = start.unwrap_or_else(|| {
            let manager = ctx.tex_manager();
            ctx.data_mut(|d| {
                let loaded = d.get_temp_mut_or_default::<Loaded>(slot);
                if loaded.first_seen.len() >= loaded.next_sweep {
                    let live = manager.read();
                    loaded.first_seen.retain(|id, _| live.meta(*id).is_some());
                    loaded.next_sweep = loaded.first_seen.len() + 64;
                }
                loaded.first_seen.insert(tex, self.now);
            });
            self.now
        });
        self.progress(ctx, self.now - start, duration, ease)
    }
    pub fn card(self, ctx: &Context, group_age: f64, index: usize, tile: bool) -> f32 {
        let delay = if tile {
            0.
        } else {
            index.min(14) as f64 * 0.028
        };
        self.progress(ctx, group_age - delay, 0.5, glide)
    }
    pub fn hover(self, ctx: &Context, id: Id, on: bool, tile: bool) -> [f32; 3] {
        if tile {
            let [highlight] = self.transition(ctx, id, on, false, &[(0.25, ease)]);
            return [highlight, 0., 0.];
        }
        self.transition(
            ctx,
            id,
            on,
            false,
            &[(0.25, ease), (0.35, glide), (0.6, glide)],
        )
    }
    pub fn play_button(
        self,
        ctx: &Context,
        id: Id,
        hover: bool,
        now: bool,
        tile: bool,
    ) -> [f32; 2] {
        let (fade, transform) = if tile { (0.2, 0.3) } else { (0.25, 0.35) };
        self.transition(
            ctx,
            id,
            hover || now,
            now,
            &[(fade, ease), (transform, spring)],
        )
    }
    fn transition<const N: usize>(
        self,
        ctx: &Context,
        id: Id,
        on: bool,
        snap: bool,
        timings: &[Timing; N],
    ) -> [f32; N] {
        let settled = [f32::from(on); N];
        if !self.enabled {
            return settled;
        }
        let transition = ctx.memory_mut(|m| {
            let active = m.caches.cache::<FramePublisher<Id, Hover<N>>>();
            let state = match active.get(&id).copied() {
                _ if snap => Hover {
                    on,
                    at: f64::NEG_INFINITY,
                    from: settled,
                },
                Some(previous) if previous.on != on => Hover {
                    on,
                    at: self.now,
                    from: previous.sample(self.now, timings),
                },
                Some(previous) => previous,
                None if on => Hover {
                    on,
                    at: self.now,
                    from: [0.; N],
                },
                None => return None,
            };
            // Timings are ordered from the shortest to the longest transition.
            let moving = self.now - state.at < timings[N - 1].0 as f64 && state.from != settled;
            if moving || on {
                active.set(id, state);
            }
            moving.then_some(state)
        });
        if let Some(state) = transition {
            super::next_frame(ctx);
            state.sample(self.now, timings)
        } else {
            settled
        }
    }
    fn progress(self, ctx: &Context, elapsed: f64, duration: f64, curve: fn(f32) -> f32) -> f32 {
        if !self.enabled || elapsed >= duration {
            return 1.;
        }
        if elapsed < 0. {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(-elapsed));
            return 0.;
        }
        super::next_frame(ctx);
        curve((elapsed / duration) as f32)
    }
}

/// A reversible wash of light, independent of the button's hit box and click state.
pub fn feedback(response: &egui::Response, hot: bool) -> f32 {
    let ctx = &response.ctx;
    Motion::current(ctx).transition(ctx, response.id.with("light"), hot, false, &[(0.15, ease)])[0]
}

#[derive(Clone, Copy)]
pub struct Wave(f32);
impl Wave {
    const END: f64 = 0.44;

    /// Short left-to-right (or top-to-bottom) lead, followed by a gentle landing.
    pub fn at(self, index: usize, count: usize) -> f32 {
        if self.0 >= Self::END as f32 {
            return 1.;
        }
        let last = count.saturating_sub(1).max(1);
        let offset = 0.1 * index.min(last) as f32 / last as f32;
        let t = ((self.0 - offset) / 0.34).clamp(0., 1.);
        1. - (1. - t).powi(3) * (1. + 2. * t)
    }
}

fn bezier(t: f32, a: f32, b: f32) -> f32 {
    let u = 1. - t;
    3. * u * t * (a * u + b * t) + t * t * t
}
// CSS advances on the curve's x axis. These timing functions have a strictly positive x derivative.
fn css_curve(x: f32, x1: f32, y1: f32, x2: f32) -> f32 {
    if x <= 0. || x >= 1. {
        return x;
    }
    let mut t = x;
    for _ in 0..5 {
        let u = 1. - t;
        let dx = 3. * (u * u * x1 + 2. * u * t * (x2 - x1) + t * t * (1. - x2));
        t = (t - (bezier(t, x1, x2) - x) / dx).clamp(0., 1.);
    }
    bezier(t, y1, 1.)
}
fn glide(x: f32) -> f32 {
    css_curve(x, 0.22, 0.9, 0.25)
}
fn ease(x: f32) -> f32 {
    css_curve(x, 0.25, 0.1, 0.25)
}
fn spring(x: f32) -> f32 {
    css_curve(x, 0.34, 1.4, 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chart_staggers_but_never_extends_its_deadline() {
        for count in [1, 4, 7, 24, 36, 500] {
            let last = count - 1;
            assert_eq!(Wave(0.).at(0, count), 0.);
            if count > 1 {
                assert!(Wave(0.15).at(0, count) > Wave(0.15).at(last, count));
            }
            let mut previous = 0.;
            for ms in 0..=440 {
                let current = Wave(ms as f32 / 1000.).at(last, count);
                assert!((previous..=1.).contains(&current));
                previous = current;
            }
            assert_eq!(previous, 1.);
        }
    }

    #[test]
    fn period_changes_restart_only_the_chart_and_leave_no_idle_frames() {
        let ctx = Context::default();
        let frame = |time, key, enabled| {
            let mut values = [0.; 2];
            let out = ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    let motion = Motion {
                        now: time,
                        enabled,
                        entered: None,
                    };
                    values = [
                        motion.wave(ui.ctx(), Id::unique("totals")).at(3, 4),
                        motion.wave(ui.ctx(), Id::unique(("chart", key))).at(6, 7),
                    ];
                },
            );
            let delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            out.drop_without_applying_deltas();
            (values, delay)
        };
        assert_eq!(frame(0., "day", true).0, [0., 0.]);
        assert_eq!(frame(0.5, "day", true).0, [1., 1.]);
        assert_eq!(frame(0.6, "week", true).0, [1., 0.]);
        assert_eq!(frame(0.7, "day", true).0, [1., 0.]);
        for time in [1.2, 1.3, 1.4] {
            assert_eq!(frame(time, "day", true).0, [1., 1.]);
        }
        assert_eq!(frame(1.5, "day", true).1, std::time::Duration::MAX);
        assert_eq!(
            frame(1.6, "year", false),
            ([1., 1.], std::time::Duration::MAX)
        );
    }

    #[test]
    fn marker_reverses_without_jumping_or_replaying_on_entry() {
        let ctx = Context::default();
        let frame = |now, x, enabled| {
            let mut result = 0.;
            let out = ctx.run_ui(
                egui::RawInput {
                    time: Some(now),
                    ..Default::default()
                },
                |ui| {
                    let motion = Motion {
                        now,
                        enabled,
                        entered: None,
                    };
                    result = motion
                        .marker(ui.ctx(), Id::unique("test marker"), egui::vec2(x, 20.))
                        .x;
                },
            );
            out.drop_without_applying_deltas();
            result
        };
        assert_eq!(frame(0., 30., true), 30.);
        assert_eq!(frame(1., 100., true), 30.);
        let halfway = frame(1.08, 100., true);
        assert!((30.0..100.).contains(&halfway));
        assert_eq!(frame(1.08, 10., true), halfway);
        assert_eq!(frame(1.4, 10., true), 10.);
        assert_eq!(frame(1.41, 60., false), 60.);
    }

    #[test]
    fn stagger_and_late_texture_finish_without_an_idle_repaint() {
        let ctx = Context::default();
        let frame = |time, loaded| {
            let mut values = [0.; 4];
            let out = ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    let ctx = ui.ctx();
                    let motion = Motion {
                        enabled: true,
                        now: ctx.time(),
                        entered: Some(0.),
                    };
                    let age = motion.age(ctx, Id::unique("grid"));
                    values = [
                        motion.page_progress(ctx),
                        motion.card(ctx, age, 42, false),
                        motion.card(ctx, age, 42, true),
                        if loaded {
                            motion.reveal(ctx, TextureId::Managed(42), 0.45)
                        } else {
                            0.
                        },
                    ];
                },
            );
            let next = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            out.drop_without_applying_deltas();
            (values, next)
        };
        frame(0., false);
        let (mid, _) = frame(0.35, false);
        assert!(mid[0] > 0. && mid[0] < 1.);
        assert_eq!(mid[1], 0.);
        assert!(mid[2] > 0. && mid[2] < 1.);
        assert_eq!(frame(1., true).0, [1., 1., 1., 0.]);
        let fade = frame(1.225, true).0[3];
        assert!((fade - ease(0.5)).abs() < 0.00001);
        for t in [1.5, 1.51, 1.52] {
            assert_eq!(frame(t, true).0, [1.; 4]);
        }
        frame(4., false);
        frame(5., false);
        let (revisited, next) = frame(10., true);
        assert_eq!(revisited[3], 1.);
        assert_eq!(next, std::time::Duration::MAX);
    }

    #[test]
    fn play_button_reverses_from_its_current_position_and_stops_repainting() {
        for tile in [false, true] {
            let ctx = Context::default();
            let frame = |time, hover, now, enabled| {
                let mut value = [0.; 2];
                let out = ctx.run_ui(
                    egui::RawInput {
                        time: Some(time),
                        ..Default::default()
                    },
                    |ui| {
                        let motion = Motion {
                            enabled,
                            now: ui.ctx().time(),
                            entered: None,
                        };
                        value = motion.play_button(ui.ctx(), Id::unique("play"), hover, now, tile);
                    },
                );
                let next = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
                out.drop_without_applying_deltas();
                (value, next)
            };
            let (fade, transform) = if tile { (0.2, 0.3) } else { (0.25, 0.35) };
            assert_eq!(frame(0., false, false, true).0, [0.; 2]);
            assert_eq!(frame(1., true, false, true).0, [0.; 2]);
            let mid = frame(1.1, true, false, true).0;
            assert!((mid[0] - ease(0.1 / fade)).abs() < 0.00001);
            assert!((mid[1] - spring(0.1 / transform)).abs() < 0.00001);
            assert_eq!(frame(1.1, false, false, true).0, mid);
            let back = frame(1.2, false, false, true).0;
            assert!(back[0] < mid[0] && back[1] < mid[1]);
            assert_eq!(frame(1.21, false, true, true).0, [1.; 2]);
            assert_eq!(frame(2., false, false, true).0, [1.; 2]);
            for t in [3., 4., 5.] {
                assert_eq!(frame(t, false, false, true).0, [0.; 2]);
            }
            assert_eq!(frame(6., false, false, true).1, std::time::Duration::MAX);
            assert_eq!(frame(7., true, false, false).0, [1.; 2]);
            assert_eq!(frame(7.01, false, false, false).0, [0.; 2]);
        }
    }

    #[test]
    fn css_time_uses_the_horizontal_coordinate() {
        for (curve, a, b, c) in [
            (glide as fn(f32) -> f32, 0.22, 0.9, 0.25),
            (ease, 0.25, 0.1, 0.25),
            (spring, 0.34, 1.4, 0.5),
        ] {
            for i in 0..=100 {
                let t = i as f32 / 100.;
                assert!((curve(bezier(t, a, c)) - bezier(t, b, 1.)).abs() < 0.00001);
            }
        }
    }
}
