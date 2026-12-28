use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use image::{Frame, RgbaImage};

use crate::call_audio::CALL_RATE;
use crate::devices::{
    CameraTest, DeviceInfo, Listening, MicrophoneTest, Microphones, PICTURE_HEIGHT, PICTURE_WIDTH, connected_cameras,
    listen, microphones,
};
use crate::palette::px;
use crate::palette::*;
use crate::store::Store;
use crate::ui::page::heading;
use crate::ui::parts::{pressable, text_button};

const METER_TICK: Duration = Duration::from_millis(50);
const METER_FALL: f32 = 0.85;
const HEARD_FROM: f32 = 0.45;
const SILENT_AFTER: Duration = Duration::from_secs(4);
const NO_PICTURE_AFTER: Duration = Duration::from_secs(5);
const PREVIEW_WIDTH: f32 = 448.;

struct Hearing {
    test: MicrophoneTest,
    since: Instant,
    level: f32,
    loudest: f32,
    _ticker: Task<()>,
}

struct Watching {
    test: CameraTest,
    _pictures: Task<()>,
    _late: Task<()>,
}

pub struct DevicesPanel {
    store: Entity<Store>,
    microphones: Microphones,
    cameras: Vec<DeviceInfo>,
    camera: Option<String>,
    starting: Option<Task<()>>,
    hearing: Option<Hearing>,
    recording: Vec<i16>,
    listening: Option<(Listening, Task<()>)>,
    microphone_problem: Option<SharedString>,
    watching: Option<Watching>,
    picture: Option<Arc<RenderImage>>,
    camera_problem: Option<SharedString>,
    _release: Subscription,
}

impl DevicesPanel {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            let (microphones, cameras) = cx
                .background_executor()
                .spawn(async { (microphones(), connected_cameras()) })
                .await;
            this.update(cx, |this, cx| {
                this.microphones = microphones;
                match cameras {
                    Ok(cameras) => this.cameras = cameras,
                    Err(problem) => this.camera_problem = Some(problem.into()),
                }
                this.camera = this.cameras.first().map(|camera| camera.id.clone());
                cx.notify();
            })
            .ok();
        })
        .detach();
        Self {
            store,
            microphones: Microphones::default(),
            cameras: Vec::new(),
            camera: None,
            starting: None,
            hearing: None,
            recording: Vec::new(),
            listening: None,
            microphone_problem: None,
            watching: None,
            picture: None,
            camera_problem: None,
            _release: cx.on_release(|this, cx| {
                if let Some(picture) = this.picture.take() {
                    cx.drop_image(picture, None);
                }
            }),
        }
    }

    fn choose_microphone(&mut self, id: String, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            store.update_settings(|settings| settings.microphone = id, cx)
        });
        if self.hearing.is_some() || self.starting.is_some() {
            self.start_hearing(cx);
        }
        cx.notify();
    }

    fn start_hearing(&mut self, cx: &mut Context<Self>) {
        self.hearing = None;
        self.listening = None;
        self.recording.clear();
        self.microphone_problem = None;
        let microphone = self.store.read(cx).settings().microphone.clone();
        let (problems, reported) = async_channel::unbounded();
        cx.spawn(async move |this, cx| {
            while let Ok(problem) = reported.recv().await {
                this.update(cx, |this, cx| {
                    this.microphone_problem = Some(SharedString::from(problem));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        self.starting = Some(cx.spawn(async move |this, cx| {
            let started = cx
                .background_executor()
                .spawn(async move {
                    MicrophoneTest::start(&microphone, move |problem: String| {
                        problems.try_send(problem).ok();
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                this.starting = None;
                match started {
                    Ok(test) => {
                        this.hearing = Some(Hearing {
                            test,
                            since: Instant::now(),
                            level: 0.,
                            loudest: 0.,
                            _ticker: Self::tick(cx),
                        })
                    }
                    Err(problem) => this.microphone_problem = Some(problem.into()),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn tick(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(METER_TICK).await;
                let kept = this.update(cx, |this, cx| {
                    if let Some(hearing) = this.hearing.as_mut() {
                        let heard = hearing.test.hear().unwrap_or(0.);
                        hearing.level = heard.max(hearing.level * METER_FALL);
                        hearing.loudest = hearing.loudest.max(heard);
                        cx.notify();
                    }
                });
                if kept.is_err() {
                    break;
                }
            }
        })
    }

    fn stop_hearing(&mut self, cx: &mut Context<Self>) {
        self.starting = None;
        if let Some(mut hearing) = self.hearing.take() {
            hearing.test.hear();
            self.recording = hearing.test.finish();
        }
        cx.notify();
    }

    fn toggle_listening(&mut self, cx: &mut Context<Self>) {
        if self.listening.take().is_some() {
            cx.notify();
            return;
        }
        match listen(&self.recording, CALL_RATE, |problem| log::error!("{problem}")) {
            Ok(playing) => {
                let length = playing.length + Duration::from_millis(300);
                let finished = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(length).await;
                    this.update(cx, |this, cx| {
                        this.listening = None;
                        cx.notify();
                    })
                    .ok();
                });
                self.listening = Some((playing, finished));
            }
            Err(problem) => self.microphone_problem = Some(problem.into()),
        }
        cx.notify();
    }

    fn choose_camera(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.camera = Some(id);
        if self.watching.is_some() {
            self.start_watching(window, cx);
        }
        self.camera_problem = None;
        cx.notify();
    }

    fn start_watching(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_watching(window, cx);
        let Some(camera) = self.camera.clone() else {
            return;
        };
        match CameraTest::start(&camera) {
            Ok(test) => {
                let pictures = test.pictures.clone();
                let shown = cx.spawn_in(window, async move |this, cx| {
                    while let Ok(picture) = pictures.recv().await {
                        if this
                            .update_in(cx, |this, window, cx| this.show(picture, window, cx))
                            .is_err()
                        {
                            return;
                        }
                    }
                    this.update_in(cx, |this, window, cx| {
                        let problem = this.watching.as_ref().map(|watching| watching.test.problem());
                        this.stop_watching(window, cx);
                        this.camera_problem = problem.map(SharedString::from);
                        cx.notify();
                    })
                    .ok();
                });
                let late = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(NO_PICTURE_AFTER).await;
                    this.update(cx, |this, cx| {
                        if this.picture.is_none() {
                            this.camera_problem =
                                Some("No picture yet. Check that the camera is not covered or switched off.".into());
                            cx.notify();
                        }
                    })
                    .ok();
                });
                self.watching = Some(Watching {
                    test,
                    _pictures: shown,
                    _late: late,
                });
            }
            Err(problem) => self.camera_problem = Some(problem.into()),
        }
        cx.notify();
    }

    fn show(&mut self, picture: Vec<u8>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pixels) = RgbaImage::from_raw(PICTURE_WIDTH, PICTURE_HEIGHT, picture) else {
            return;
        };
        let picture = Arc::new(RenderImage::new(vec![Frame::new(pixels)]));
        self.camera_problem = None;
        if let Some(previous) = self.picture.replace(picture) {
            cx.drop_image(previous, Some(window));
        }
        cx.notify();
    }

    fn stop_watching(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.watching = None;
        self.camera_problem = None;
        if let Some(picture) = self.picture.take() {
            cx.drop_image(picture, Some(window));
        }
        cx.notify();
    }

    fn render_meter(&self) -> impl IntoElement {
        let hearing = self.hearing.as_ref();
        let level = hearing.map_or(0., |hearing| hearing.level);
        let hint = if hearing.is_some_and(|hearing| hearing.loudest >= HEARD_FROM) {
            "Your microphone works."
        } else if hearing.is_some_and(|hearing| hearing.since.elapsed() >= SILENT_AFTER) {
            "No sound yet. Check that this microphone is not muted, or choose another one."
        } else {
            "Say something. The bar moves when your microphone hears you."
        };
        div()
            .px(px(12.))
            .pt(px(6.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .id("microphone-level")
                    .role(Role::Meter)
                    .aria_label("Microphone level")
                    .aria_min_numeric_value(0.)
                    .aria_max_numeric_value(100.)
                    .aria_numeric_value((level * 100.).round() as f64)
                    .h(px(8.))
                    .w_full()
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(themed_rgb(FILE_ICON))
                    .child(div().h_full().w(relative(level)).rounded(px(4.)).bg(themed_rgb(ACCENT))),
            )
            .child(note(hint))
    }

    fn render_microphone(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let chosen = self.store.read(cx).settings().microphone.clone();
        let testing = self.hearing.is_some() || self.starting.is_some();
        let missing = !chosen.is_empty() && !self.microphones.all.iter().any(|device| device.id == chosen);
        let default = match &self.microphones.default {
            Some(name) => format!("System default ({name})"),
            None => "System default".to_string(),
        };
        let mut choices = vec![choice("microphone-default".into(), default, chosen.is_empty() || missing)
            .on_click(cx.listener(|this, _, _, cx| this.choose_microphone(String::new(), cx)))];
        choices.extend(self.microphones.all.iter().enumerate().map(|(ix, device)| {
            let id = device.id.clone();
            choice(("microphone", ix).into(), device.name.clone(), chosen == device.id)
                .on_click(cx.listener(move |this, _, _, cx| this.choose_microphone(id.clone(), cx)))
        }));
        div()
            .child(
                device_row("Microphone", "Used for calls and voice notes.")
                    .when(!testing && !self.recording.is_empty(), |el| {
                        let label = if self.listening.is_some() { "Stop playing" } else { "Listen back" };
                        el.child(
                            text_button("microphone-listen", label, false)
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_listening(cx))),
                        )
                    })
                    .child(
                        text_button("microphone-test", if testing { "Stop" } else { "Test" }, !testing).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if testing {
                                    this.stop_hearing(cx);
                                } else {
                                    this.start_hearing(cx);
                                }
                            }),
                        ),
                    ),
            )
            .child(choice_list("microphones", "Microphone").children(choices))
            .when(testing, |el| el.child(self.render_meter()))
            .when_some(self.microphone_problem.clone(), |el, problem| el.child(alert("microphone-problem", problem)))
    }

    fn render_camera(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let testing = self.watching.is_some();
        let choices = self.cameras.iter().enumerate().map(|(ix, camera)| {
            let id = camera.id.clone();
            choice(("camera", ix).into(), camera.name.clone(), self.camera.as_ref() == Some(&camera.id))
                .on_click(cx.listener(move |this, _, window, cx| this.choose_camera(id.clone(), window, cx)))
        });
        let choices: Vec<_> = choices.collect();
        let none = self.cameras.is_empty();
        div()
            .child(
                device_row("Camera", "Only for this test. Kwebbol has no video calls yet.").when(!none, |el| {
                    el.child(
                        text_button("camera-test", if testing { "Stop" } else { "Test" }, !testing).on_click(
                            cx.listener(move |this, _, window, cx| {
                                if testing {
                                    this.stop_watching(window, cx);
                                } else {
                                    this.start_watching(window, cx);
                                }
                            }),
                        ),
                    )
                }),
            )
            .when(none && self.camera_problem.is_none(), |el| el.child(div().px(px(12.)).child(note("No camera is connected."))))
            .when(!none, |el| el.child(choice_list("cameras", "Camera").children(choices)))
            .when(testing, |el| {
                let frame = div()
                    .id("camera-picture")
                    .role(Role::Image)
                    .aria_label("Live camera picture")
                    .mx(px(12.))
                    .mt(px(8.))
                    .w(px(PREVIEW_WIDTH))
                    .max_w_full()
                    .h(px(PREVIEW_WIDTH * PICTURE_HEIGHT as f32 / PICTURE_WIDTH as f32))
                    .rounded(px(10.))
                    .overflow_hidden()
                    .bg(themed_rgb(BAND))
                    .flex()
                    .items_center()
                    .justify_center();
                el.child(match &self.picture {
                    Some(picture) => frame.child(img(picture.clone()).size_full().rounded(px(10.))),
                    None => frame.child(note("Turning on the camera…")),
                })
            })
            .when_some(self.camera_problem.clone(), |el, problem| el.child(alert("camera-problem", problem)))
    }
}

fn note(text: &'static str) -> Div {
    div().text_size(text_px(12.5)).text_color(themed_rgb(tertiary())).child(text)
}

fn alert(id: &'static str, problem: SharedString) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Alert)
        .aria_label(problem.clone())
        .px(px(12.))
        .pt(px(8.))
        .text_size(text_px(12.5))
        .text_color(themed_rgb(STRONG))
        .child(problem)
}

fn device_row(title: &'static str, body: &'static str) -> Div {
    div()
        .px(px(12.))
        .py(px(10.))
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                .child(note(body)),
        )
}

fn choice_list(id: &'static str, label: &'static str) -> Stateful<Div> {
    div().id(id).role(Role::RadioGroup).aria_label(label).flex().flex_col().gap(px(2.))
}

fn choice(id: ElementId, label: String, on: bool) -> Stateful<Div> {
    pressable(div().id(id), Role::RadioButton, label.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .h(px(34.))
        .px(px(12.))
        .rounded(px(8.))
        .flex()
        .items_center()
        .gap(px(10.))
        .cursor_pointer()
        .text_color(themed_rgb(if on { PRIMARY } else { SECONDARY }))
        .when(on, |el| el.bg(themed_rgb(ACTIVE)))
        .when(!on, |el| el.hover(|style| style.bg(themed_rgb(HOVER)).text_color(themed_rgb(PRIMARY))))
        .child(div().size(px(8.)).flex_none().rounded_full().bg(themed_rgb(if on { ACCENT } else { FILE_ICON })))
        .child(div().min_w(px(0.)).truncate().child(label))
}

impl Render for DevicesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .child(heading("devices", 2, "Microphone and camera").px(px(12.)).pb(px(6.)))
            .child(self.render_microphone(cx))
            .child(div().pt(px(14.)).child(self.render_camera(cx)))
    }
}
