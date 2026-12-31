use super::*;
use ::image::{Frame, RgbaImage};
use std::{f64::consts::TAU, sync::Arc, time::Instant};

const SIDE: u32 = 208;
const PERIOD: f64 = 1.8;
const RAMP: f64 = 0.22;

unsafe extern "C" {
    fn sb_rotate_label(src: *const u8, dst: *mut u8, side: usize, radians: f32) -> bool;
}

#[derive(Default)]
struct Motor {
    since: Option<Instant>,
    angle: f64,
    speed: f64,
    running: bool,
}

impl Motor {
    // Integrate a linear speed ramp so a missed refresh or a quick reversal
    // of play/pause never resets the angle or the angular velocity.
    fn sample(&self, now: Instant) -> (f64, f64) {
        let t = self.since.map_or(0., |start| {
            now.saturating_duration_since(start).as_secs_f64()
        });
        let target = if self.running { 1. } else { 0. };
        let ramp = RAMP * (target - self.speed).abs();
        let dt = t.min(ramp);
        let speed = if t >= ramp {
            target
        } else {
            self.speed + (target - self.speed) * dt / ramp
        };
        let travel = (self.speed + speed) * 0.5 * dt + target * (t - dt);
        ((self.angle + TAU * travel / PERIOD).rem_euclid(TAU), speed)
    }
    fn switch(&mut self, running: bool, now: Instant) {
        if running != self.running {
            (self.angle, self.speed) = self.sample(now);
            self.running = running;
            self.since = Some(now)
        }
    }
}

#[derive(Default)]
pub struct Spin {
    motor: Motor,
    source: Option<RgbaImage>,
    frame: Option<(f32, Arc<RenderImage>)>,
    #[cfg(feature = "smoke")]
    pub samples: Vec<Instant>,
}

fn rotate(src: &RgbaImage, angle: f32) -> Arc<RenderImage> {
    let mut dst = RgbaImage::new(SIDE, SIDE);
    // Source and destination are distinct, equally sized four-channel buffers.
    if !unsafe { sb_rotate_label(src.as_ptr(), dst.as_mut_ptr(), SIDE as usize, angle) } {
        dst.clone_from(src);
    }
    Arc::new(RenderImage::new(vec![Frame::new(dst)]))
}

impl Spin {
    pub fn set_playing(&mut self, running: bool) {
        self.motor.switch(running, Instant::now())
    }
    pub fn ready(&self) -> bool {
        self.source.is_some()
    }
    pub fn clear(&mut self, cx: &mut App) {
        self.source = None;
        if let Some((_, frame)) = self.frame.take() {
            cx.drop_image(frame, None)
        }
        #[cfg(feature = "smoke")]
        self.samples.clear();
    }
}

impl Render for Spin {
    fn render(&mut self, win: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let (angle, speed) = self.motor.sample(now);
        if self.motor.running || speed > 0. {
            win.request_animation_frame();
            #[cfg(feature = "smoke")]
            if self.source.is_some() && self.samples.len() < 240 {
                self.samples.push(now)
            }
        }
        let phase = angle as f32;
        if let Some(src) = &self.source
            && self.frame.as_ref().is_none_or(|(a, _)| *a != phase)
        {
            let next = rotate(src, phase);
            if let Some((_, old)) = self.frame.replace((phase, next)) {
                let _ = win.drop_image(old);
            }
        }
        let label = self.frame.as_ref().map(|(_, image)| image.clone());
        canvas(
            |_, _, _| (),
            move |bounds, _, win, _| {
                let center = bounds.center();
                if let Some(label) = &label {
                    let area =
                        Bounds::new(center - point(px(52.), px(52.)), size(px(104.), px(104.)));
                    let _ = win.paint_image(area, area, px(52.).into(), label.clone(), 0, false);
                }
                let polar = |r: f32, a: f32| center + point(px(r * a.cos()), px(r * a.sin()));
                for (start, alpha) in [(phase, 0x33), (phase + 3.1, 0x1c)] {
                    let mut glints = PathBuilder::stroke(px(1.));
                    for ring in 0..28 {
                        let r = 60. + ring as f32 * 2.6;
                        let angle = start + (ring % 5) as f32 * 0.023;
                        glints.move_to(polar(r, angle));
                        for k in 1..=8 {
                            glints.line_to(polar(r, angle + 0.032 * k as f32))
                        }
                    }
                    if let Ok(path) = glints.build() {
                        win.paint_path(path, rgba(0xffefd000 | alpha))
                    }
                }
                let marker = polar(46., phase) - point(px(2.5), px(2.5));
                win.paint_quad(
                    fill(Bounds::new(marker, size(px(5.), px(5.))), rgb(0xffe6bf))
                        .corner_radii(px(2.5)),
                );
            },
        )
        .absolute()
        .size_full()
    }
}
impl Desktop {
    pub fn prepare_label(&mut self, cx: &mut Context<Self>) {
        self.spin.update(cx, |v, cx| v.clear(cx));
        let Some(cover) = self.lib.cover.clone() else {
            return;
        };
        let stamp = (self.epoch, self.lib.generation);
        let job = cx.background_spawn(async move {
            let mut bgra = ::image::load_from_memory(&cover.bytes)
                .ok()?
                .resize_to_fill(SIDE, SIDE, ::image::imageops::FilterType::Triangle)
                .into_rgba8();
            for pixel in bgra.pixels_mut() {
                pixel.0.swap(0, 2)
            }
            Some(bgra)
        });
        cx.spawn(async move |view, cx| {
            let source = job.await;
            _ = view.update(cx, |v, cx| {
                if stamp == (v.epoch, v.lib.generation) {
                    v.spin.update(cx, |spin, _| spin.source = source);
                    cx.notify()
                }
            });
        })
        .detach()
    }
}

#[::core::prelude::v1::test]
fn clockwise_and_continuous() {
    let mut image = RgbaImage::new(SIDE, SIDE);
    for y in 46..57 {
        for x in 99..110 {
            image.put_pixel(x, y, ::image::Rgba([255; 4]));
        }
    }
    let quarter = rotate(&image, std::f32::consts::FRAC_PI_2);
    assert!(quarter.as_bytes(0).unwrap()[(104 * 208 + 156) * 4] > 240);
    let at = |ms| rotate(&image, (TAU * ms / 1800.) as f32);
    assert_ne!(at(0.).as_bytes(0), at(8.33).as_bytes(0));
    assert_ne!(at(8.33).as_bytes(0), at(16.67).as_bytes(0));
}

#[::core::prelude::v1::test]
fn speed_and_pause() {
    let mut motor = Motor::default();
    let now = Instant::now();
    let t = |ms| now + Duration::from_millis(ms);
    motor.switch(true, now);
    assert_eq!(motor.sample(now), (0., 0.));
    let full = motor.sample(t(220));
    assert_eq!(full.1, 1.);
    assert!((motor.sample(t(2020)).0 - full.0).abs() < 1e-8);
    motor.switch(false, t(2020));
    let half = motor.sample(t(2130));
    assert!((half.1 - 0.5).abs() < 1e-8);
    motor.switch(true, t(2130));
    assert_eq!(motor.sample(t(2130)), half);
    motor.switch(false, t(2450));
    assert_eq!(motor.sample(t(2670)), motor.sample(t(3600)));
}
