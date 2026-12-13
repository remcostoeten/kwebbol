use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use image::{Frame, RgbaImage};

use crate::assets::icon_path;
use crate::model::duration;
use crate::palette::px;
use crate::palette::*;
use crate::player::{Clip, FRAME_RATE, Playback, probe, streamable};
use crate::ui::parts::pressable;

const SKIP_SECONDS: f32 = 5.;
const INK: u32 = 0xf2f2f2;
const CANNOT_PLAY: &str = "This video cannot be played here. Open it in another app instead.";

pub struct VideoPlayer {
    gif: bool,
    known_length: f32,
    source: Option<(Arc<[u8]>, Clip)>,
    playback: Option<(Playback, Task<()>)>,
    turn: u64,
    offset: f32,
    since: Option<Instant>,
    picture: Option<Arc<RenderImage>>,
    problem: Option<SharedString>,
    track: Rc<Cell<Bounds<Pixels>>>,
    slider: FocusHandle,
    _release: Subscription,
}

impl VideoPlayer {
    /**
     * @name new
     * @description Reads a downloaded video into memory off the window thread and plays it. A GIF plays without sound and repeats.
     *
     * @example
     * let player = cx.new(|cx| VideoPlayer::new(path, false, 12, cx));
     */
    pub fn new(path: SharedString, gif: bool, seconds: u32, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { load(&path) })
                .await;
            this.update(cx, |this, cx| match loaded {
                Ok(source) => {
                    this.source = Some(source);
                    this.play(0., cx);
                }
                Err(problem) => {
                    this.problem = Some(problem.into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        Self {
            gif,
            known_length: seconds as f32,
            source: None,
            playback: None,
            turn: 0,
            offset: 0.,
            since: None,
            picture: None,
            problem: None,
            track: Rc::default(),
            slider: cx.focus_handle().tab_index(0).tab_stop(true),
            _release: cx.on_release(|this, cx| {
                if let Some(picture) = this.picture.take() {
                    cx.drop_image(picture, None);
                }
            }),
        }
    }

    pub fn slider_focused(&self, window: &Window) -> bool {
        self.slider.is_focused(window)
    }

    fn length(&self) -> f32 {
        self.source
            .as_ref()
            .map(|(_, clip)| clip.seconds)
            .filter(|seconds| *seconds > 0.)
            .unwrap_or(self.known_length)
            .max(1.)
    }

    fn position(&self) -> f32 {
        let played = self.since.map_or(0., |since| since.elapsed().as_secs_f32());
        (self.offset + played).min(self.length())
    }

    fn play(&mut self, from: f32, cx: &mut Context<Self>) {
        let Some((data, clip)) = self.source.clone() else {
            return;
        };
        self.turn = self.turn.wrapping_add(1);
        let turn = self.turn;
        self.playback = None;
        self.offset = from;
        self.since = Some(Instant::now());
        self.problem = None;
        let muted = self.gif;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let started = cx
                .background_executor()
                .spawn(async move { Playback::start(data, &clip, from, muted) })
                .await;
            this.update(cx, |this, cx| match started {
                Ok(playback) if this.turn == turn => this.watch(playback, cx),
                Ok(_) => {}
                Err(problem) => {
                    if this.turn == turn {
                        this.since = None;
                        this.problem = Some(problem.into());
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn watch(&mut self, playback: Playback, cx: &mut Context<Self>) {
        let turn = self.turn;
        let frames = playback.frames.clone();
        let (width, height) = (playback.width, playback.height);
        self.since = Some(Instant::now());
        let shown = cx.spawn(async move |this, cx| {
            let started = Instant::now();
            let step = Duration::from_secs_f32(1. / FRAME_RATE);
            let mut count: u32 = 0;
            let mut drawn = false;
            while let Ok(frame) = frames.recv().await {
                let due = started + step * count;
                count += 1;
                let now = Instant::now();
                if due > now {
                    cx.background_executor().timer(due - now).await;
                } else if !frames.is_empty() {
                    continue;
                }
                drawn = true;
                if this
                    .update(cx, |this, cx| this.show(frame, width, height, cx))
                    .is_err()
                {
                    return;
                }
            }
            this.update(cx, |this, cx| this.ended(turn, drawn, cx)).ok();
        });
        self.playback = Some((playback, shown));
    }

    fn show(&mut self, frame: Vec<u8>, width: u32, height: u32, cx: &mut Context<Self>) {
        let Some(pixels) = RgbaImage::from_raw(width, height, frame) else {
            return;
        };
        let picture = Arc::new(RenderImage::new(vec![Frame::new(pixels)]));
        if let Some(previous) = self.picture.replace(picture) {
            cx.drop_image(previous, None);
        }
        cx.notify();
    }

    fn ended(&mut self, turn: u64, drawn: bool, cx: &mut Context<Self>) {
        if self.turn != turn {
            return;
        }
        if self.gif && drawn {
            return self.play(0., cx);
        }
        if !drawn && self.offset == 0. {
            self.problem = Some(CANNOT_PLAY.into());
        }
        self.turn = self.turn.wrapping_add(1);
        self.playback = None;
        self.since = None;
        self.offset = 0.;
        cx.notify();
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.since.is_none() {
            let from = if self.offset >= self.length() {
                0.
            } else {
                self.offset
            };
            return self.play(from, cx);
        }
        self.offset = self.position();
        self.since = None;
        self.turn = self.turn.wrapping_add(1);
        self.playback = None;
        cx.notify();
    }

    fn seek(&mut self, to: f32, cx: &mut Context<Self>) {
        let to = to.clamp(0., self.length());
        if self.since.is_some() {
            self.play(to, cx);
        } else {
            self.offset = to;
            cx.notify();
        }
    }

    fn skip(&mut self, by: f32, cx: &mut Context<Self>) {
        self.seek(self.position() + by, cx);
    }

    fn controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.since.is_some();
        let length = self.length();
        let at = self.position();
        let measured = self.track.clone();
        let track = self.track.clone();
        let entity = cx.entity().downgrade();
        let entity_back = entity.clone();
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(48.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .bg(rgba(0x000000b3))
            .text_color(rgb(INK))
            .child(
                pressable(
                    div().id("video-play"),
                    Role::Button,
                    if running { "Pause video" } else { "Play video" },
                )
                .focus_visible(|style| style.bg(rgba(0xffffff3d)))
                .size(px(32.))
                .flex_none()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|style| style.bg(rgba(0xffffff1f)))
                .on_click(cx.listener(|this, _, _, cx| this.toggle(cx)))
                .child(
                    svg()
                        .path(icon_path(if running { "pause" } else { "play" }))
                        .size(px(16.))
                        .text_color(rgb(INK)),
                ),
            )
            .when(!self.gif, |el| {
                el.child(
                    pressable(div().id("video-position"), Role::Slider, "Video position")
                        .track_focus(&self.slider)
                        .focus_visible(|style| style.bg(rgba(0xffffff1f)))
                        .aria_value(format!(
                            "{} of {}",
                            duration(at as u32),
                            duration(length as u32)
                        ))
                        .aria_numeric_value(at as f64)
                        .aria_min_numeric_value(0.)
                        .aria_max_numeric_value(length as f64)
                        .aria_numeric_value_step(SKIP_SECONDS as f64)
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(28.))
                        .px(px(6.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                            let x = match event {
                                ClickEvent::Mouse(event) => event.up.position.x,
                                ClickEvent::Touch(event) => event.position.x,
                                ClickEvent::Keyboard(_) => return,
                            };
                            let bounds = measured.get();
                            let width = f32::from(bounds.size.width);
                            if width <= 0. {
                                return;
                            }
                            let fraction = (f32::from(x - bounds.left()) / width).clamp(0., 1.);
                            this.seek(fraction * this.length(), cx);
                        }))
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            let by = match event.keystroke.key.as_str() {
                                "left" => -SKIP_SECONDS,
                                "right" => SKIP_SECONDS,
                                _ => return,
                            };
                            cx.stop_propagation();
                            this.skip(by, cx);
                        }))
                        .on_a11y_action(AccessibleAction::Increment, move |_, _, cx| {
                            entity
                                .update(cx, |this, cx| this.skip(SKIP_SECONDS, cx))
                                .ok();
                        })
                        .on_a11y_action(AccessibleAction::Decrement, move |_, _, cx| {
                            entity_back
                                .update(cx, |this, cx| this.skip(-SKIP_SECONDS, cx))
                                .ok();
                        })
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .h(px(4.))
                                .rounded(px(2.))
                                .bg(rgba(0xffffff3d))
                                .child(
                                    canvas(move |bounds, _, _| track.set(bounds), |_, _, _, _| {})
                                        .absolute()
                                        .top_0()
                                        .left_0()
                                        .size_full(),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .left_0()
                                        .h_full()
                                        .w(relative(at / length))
                                        .rounded(px(2.))
                                        .bg(themed_rgb(ACCENT)),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .min_w(px(84.))
                        .text_size(text_px(12.5))
                        .child(format!(
                            "{} / {}",
                            duration(at as u32),
                            duration(length as u32)
                        )),
                )
            })
    }
}

impl Render for VideoPlayer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = self.source.is_some();
        let note: Option<SharedString> = match &self.problem {
            Some(problem) => Some(problem.clone()),
            None if !ready => Some("Preparing the video…".into()),
            None => None,
        };
        div()
            .size_full()
            .relative()
            .when_some(self.picture.clone(), |el, picture| {
                el.bg(rgb(0x000000)).child(img(picture).size_full())
            })
            .when_some(note, |el, note| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .id("video-note")
                                .role(Role::Alert)
                                .aria_label(note.clone())
                                .max_w(px(320.))
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .bg(rgba(0x000000cc))
                                .text_color(rgb(INK))
                                .text_size(text_px(12.5))
                                .child(note),
                        ),
                )
            })
            .when(ready, |el| el.child(self.controls(cx)))
    }
}

fn load(path: &str) -> Result<(Arc<[u8]>, Clip), String> {
    let data = crate::security::data_key()
        .and_then(|key| crate::security::read_media_file(Path::new(path), &key))
        .map_err(|_| "Could not read this video".to_string())?;
    let data: Arc<[u8]> = streamable(&data).unwrap_or(data).into();
    let clip = probe(data.clone())?;
    Ok((data, clip))
}
