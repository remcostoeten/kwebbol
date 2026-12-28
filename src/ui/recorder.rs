use std::time::{Duration, Instant};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::devices::{Listening, listen};
use crate::model::{VoiceNote, duration};
use crate::palette::px;
use crate::palette::*;
use crate::store::Store;
use crate::ui::parts::{icon, icon_button, pressable};
use crate::voice::{VOICE_RATE, VoiceRecording, bars, open_voice_input};

const TICK: Duration = Duration::from_millis(50);
const LIVE_BARS: usize = 180;
const REVIEW_BARS: usize = 72;
const BAR_WIDTH: f32 = 3.;
const BAR_LOW: f32 = 3.;
const BAR_HIGH: f32 = 26.;

pub enum RecorderEvent {
    Send,
    Deleted,
}

struct Preview {
    _sound: Listening,
    started: Instant,
    from: f32,
}

pub struct Recorder {
    store: Entity<Store>,
    recording: VoiceRecording,
    opening: Option<Task<()>>,
    preview: Option<Preview>,
    heard: f32,
    sending: bool,
    ticker: Option<Task<()>>,
}

impl EventEmitter<RecorderEvent> for Recorder {}

impl Recorder {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let mut recorder = Self {
            store,
            recording: VoiceRecording::default(),
            opening: None,
            preview: None,
            heard: 0.,
            sending: false,
            ticker: None,
        };
        recorder.resume(cx);
        recorder
    }

    pub fn is_live(&self) -> bool {
        self.opening.is_some() || self.recording.is_live()
    }

    pub fn is_empty(&self) -> bool {
        self.recording.samples().is_empty()
    }

    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.is_live() {
            self.pause(cx);
        } else {
            self.resume(cx);
        }
    }

    pub fn pause(&mut self, cx: &mut Context<Self>) {
        self.opening = None;
        self.recording.pause();
        self.heard = 0.;
        cx.notify();
    }

    fn resume(&mut self, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        self.preview = None;
        let microphone = self.store.read(cx).settings().microphone.clone();
        let (problems, reported) = async_channel::unbounded::<String>();
        let store = self.store.clone();
        cx.spawn(async move |_, cx| {
            while let Ok(problem) = reported.recv().await {
                store.update(cx, |store, cx| store.report_error(problem, cx));
            }
        })
        .detach();
        self.opening = Some(cx.spawn(async move |this, cx| {
            let opened = cx
                .background_executor()
                .spawn(async move {
                    open_voice_input(&microphone, move |problem| {
                        problems.try_send(problem).ok();
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                this.opening = None;
                match opened {
                    Ok(input) => {
                        this.recording.record(input);
                        this.ensure_ticker(cx);
                    }
                    Err(problem) => {
                        this.store.update(cx, |store, cx| store.report_error(problem, cx));
                        if this.is_empty() {
                            cx.emit(RecorderEvent::Deleted);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub fn prepare(&mut self, cx: &mut Context<Self>) -> Option<(Vec<i16>, VoiceNote)> {
        if self.sending {
            return None;
        }
        self.pause(cx);
        self.preview = None;
        if self.is_empty() {
            return None;
        }
        self.sending = true;
        Some((self.recording.samples().to_vec(), self.recording.note()))
    }

    pub fn send_failed(&mut self, cx: &mut Context<Self>) {
        self.sending = false;
        cx.notify();
    }

    fn position(&self) -> f32 {
        match &self.preview {
            Some(preview) => (preview.from + preview.started.elapsed().as_secs_f32()).min(self.recording.seconds()),
            None => self.heard,
        }
    }

    fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview.is_some() {
            self.heard = self.position();
            self.preview = None;
            cx.notify();
            return;
        }
        let samples = self.recording.samples();
        let from = ((self.heard * VOICE_RATE as f32) as usize).min(samples.len());
        match listen(&samples[from..], VOICE_RATE, |problem| log::error!("{problem}")) {
            Ok(sound) => {
                self.preview = Some(Preview {
                    _sound: sound,
                    started: Instant::now(),
                    from: self.heard,
                });
                self.ensure_ticker(cx);
            }
            Err(problem) => self.store.update(cx, |store, cx| store.report_error(problem, cx)),
        }
        cx.notify();
    }

    fn ensure_ticker(&mut self, cx: &mut Context<Self>) {
        if self.ticker.is_some() {
            return;
        }
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let busy = this.update(cx, |this, cx| {
                    this.recording.take_in();
                    if this.preview.is_some() && this.position() >= this.recording.seconds() {
                        this.preview = None;
                        this.heard = 0.;
                    }
                    cx.notify();
                    let busy = this.recording.is_live() || this.preview.is_some();
                    if !busy {
                        this.ticker = None;
                    }
                    busy
                });
                if !busy.unwrap_or(false) {
                    break;
                }
            }
        }));
    }

    fn render_live(&self) -> impl IntoElement {
        let levels = self.recording.levels();
        let shown = &levels[levels.len().saturating_sub(LIVE_BARS)..];
        div()
            .flex_1()
            .min_w(px(0.))
            .h(px(BAR_HIGH))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(2.))
            .children(shown.iter().map(|level| bar(*level, true).flex_none().w(px(BAR_WIDTH))))
    }

    fn render_review(&self) -> impl IntoElement {
        let total = self.recording.seconds().max(0.01);
        let reached = self.position() / total * REVIEW_BARS as f32;
        div()
            .flex_1()
            .min_w(px(0.))
            .h(px(BAR_HIGH))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(1.))
            .children(
                bars(self.recording.levels(), REVIEW_BARS)
                    .into_iter()
                    .enumerate()
                    .map(|(ix, level)| bar(level, (ix as f32) < reached).flex_1().max_w(px(BAR_WIDTH))),
            )
    }
}

fn bar(level: f32, strong: bool) -> Div {
    div()
        .h(px(BAR_LOW + level * (BAR_HIGH - BAR_LOW)))
        .rounded(px(2.))
        .bg(themed_rgb(if strong { STRONG } else { WAVE }))
}

fn control(id: &'static str, glyph: &'static str, label: &'static str, hint: &'static str) -> Stateful<Div> {
    icon_button(id, glyph, 18., false)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(hint).build(window, cx))
}

impl Render for Recorder {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let live = self.is_live();
        let shown = if live || (self.preview.is_none() && self.heard == 0.) {
            self.recording.seconds()
        } else {
            self.position()
        };
        let state = if live { "Recording" } else { "Recording paused" };
        div()
            .id("recorder")
            .role(Role::Group)
            .aria_label(state)
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(px(16.))
            .pr(px(8.))
            .py(px(7.))
            .rounded(px(10.))
            .bg(themed_rgb(BAND))
            .child(
                control("recorder-delete", "trash", "Delete recording", "Delete")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(RecorderEvent::Deleted))),
            )
            .child(if live {
                div()
                    .size(px(34.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(10.)).rounded_full().bg(themed_rgb(ACCENT)))
                    .into_any_element()
            } else {
                let (glyph, label) = if self.preview.is_some() { ("pause", "Stop listening") } else { ("play", "Listen back") };
                control("recorder-listen", glyph, label, "Listen back")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_preview(cx)))
                    .into_any_element()
            })
            .child(
                div()
                    .flex_none()
                    .min_w(px(38.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(duration(shown as u32)),
            )
            .child(if live {
                self.render_live().into_any_element()
            } else {
                self.render_review().into_any_element()
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(4.))
                    .when(!self.sending, |el| {
                        let (glyph, label) = if live { ("pause", "Pause") } else { ("mic", "Continue recording") };
                        el.child(
                            control("recorder-pause", glyph, label, "Pause or continue")
                                .on_click(cx.listener(|this, _, _, cx| this.toggle(cx))),
                        )
                    })
                    .child(
                        pressable(
                            div().id("recorder-send"),
                            Role::Button,
                            if self.sending { "Sending voice note" } else { "Send voice note" },
                        )
                        .size(px(34.))
                        .flex_none()
                        .rounded(px(8.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(themed_rgb(if self.sending { FILE_ICON } else { ACCENT }))
                        .when(!self.sending, |el| {
                            el.cursor_pointer()
                                .hover(|style| style.bg(themed_rgb(ACCENT_ACTIVE)))
                                .focus_visible(|style| style.bg(themed_rgb(ACCENT_ACTIVE)))
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(RecorderEvent::Send)))
                        })
                        .child(icon("send", 19., if self.sending { SECONDARY } else { ON_ACCENT })),
                    ),
            )
    }
}
