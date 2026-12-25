use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::images::{Fit, picture, profile_picture};
use crate::model::{initials, tint_for};
use crate::palette::px;
use crate::palette::*;
use crate::store::Store;
use crate::ui::page::heading;
use crate::ui::parts::{avatar, text_button};

const PORTRAIT: f32 = 96.;
const LONGEST_NAME: usize = 25;
const LONGEST_ABOUT: usize = 139;

pub struct ProfilePanel {
    store: Entity<Store>,
    name: Entity<InputState>,
    about: Entity<InputState>,
    shown_name: SharedString,
    shown_about: SharedString,
    confirm_remove: bool,
    problem: Option<&'static str>,
    _subscriptions: Vec<Subscription>,
}

impl ProfilePanel {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Your name"));
        let about = cx.new(|cx| InputState::new(window, cx).placeholder("About"));
        let subscriptions = vec![
            cx.observe_in(&store, window, |this, _, window, cx| {
                this.follow(window, cx)
            }),
            cx.subscribe_in(&name, window, |this, _, event: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.save_name(cx);
                }
            }),
            cx.subscribe_in(&about, window, |this, _, event: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.save_about(cx);
                }
            }),
        ];
        if store.read(cx).linked() {
            store.update(cx, |store, cx| store.load_profile(cx));
        }
        let mut panel = Self {
            store,
            name,
            about,
            shown_name: SharedString::default(),
            shown_about: SharedString::default(),
            confirm_remove: false,
            problem: None,
            _subscriptions: subscriptions,
        };
        panel.follow(window, cx);
        panel
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let name = store.me().clone();
        let about = store.profile().about.clone().unwrap_or_default();
        if name != self.shown_name {
            follow_field(&self.name, &self.shown_name, &name, window, cx);
            self.shown_name = name;
        }
        if about != self.shown_about {
            follow_field(&self.about, &self.shown_about, &about, window, cx);
            self.shown_about = about;
        }
        cx.notify();
    }

    fn save_name(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_string();
        self.problem = match name.chars().count() {
            0 => Some("Write your name first."),
            count if count > LONGEST_NAME => Some("Use at most 25 characters for your name."),
            _ => None,
        };
        if self.problem.is_none() {
            self.store.update(cx, |store, cx| store.set_name(name, cx));
        }
        cx.notify();
    }

    fn save_about(&mut self, cx: &mut Context<Self>) {
        let about = self.about.read(cx).value().trim().to_string();
        // An empty field before the text is loaded must not remove the one on your phone.
        if about.is_empty() && self.store.read(cx).profile().about.is_none() {
            return;
        }
        self.problem = (about.chars().count() > LONGEST_ABOUT)
            .then_some("Use at most 139 characters for your about text.");
        if self.problem.is_none() {
            self.store
                .update(cx, |store, cx| store.set_about(about, cx));
        }
        cx.notify();
    }

    fn choose_picture(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let jpeg = cx
                .background_executor()
                .spawn(async move {
                    std::fs::read(path)
                        .ok()
                        .and_then(|data| profile_picture(&data))
                })
                .await;
            this.update(cx, |this, cx| {
                match jpeg {
                    Some(jpeg) => {
                        this.problem = None;
                        this.store
                            .update(cx, |store, cx| store.set_picture(jpeg, cx));
                    }
                    None => {
                        this.problem =
                            Some("Could not read that picture. Choose a JPEG, PNG or WebP photo.");
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_picture(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let store = self.store.read(cx);
        let name = store.me().clone();
        let path = store.profile().picture.clone();
        let has_picture = path.is_some();
        let portrait = path
            .and_then(|path| picture(&path, Fit::Avatar, window, cx))
            .map(|image| {
                img(image)
                    .size(px(PORTRAIT))
                    .flex_none()
                    .rounded_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element()
            })
            .unwrap_or_else(|| {
                avatar(initials(&name), tint_for(&name), PORTRAIT).into_any_element()
            });
        let confirm = self.confirm_remove;
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(10.))
            .child(portrait)
            .child(div().flex_1())
            .child(
                text_button("profile-picture", "Change picture", false)
                    .on_click(cx.listener(|this, _, _, cx| this.choose_picture(cx))),
            )
            .when(has_picture, |el| {
                let label = if confirm {
                    "Click again to remove"
                } else {
                    "Remove picture"
                };
                el.child(
                    text_button("profile-picture-remove", label, confirm).on_click(cx.listener(
                        |this, _, _, cx| {
                            if this.confirm_remove {
                                this.store.update(cx, |store, cx| store.remove_picture(cx));
                            }
                            this.confirm_remove = !this.confirm_remove;
                            cx.notify();
                        },
                    )),
                )
            })
    }
}

impl Render for ProfilePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let about_failed = self.store.read(cx).profile().about_failed;
        let problem = self
            .problem
            .or(about_failed.then_some("Could not load your about text. Check your connection."));
        div()
            .child(heading("profile", 2, "Profile").px(px(12.)).pb(px(6.)))
            .child(self.render_picture(window, cx))
            .child(field_row(
                "Name",
                &self.name,
                text_button("profile-name", "Save", false)
                    .aria_label("Save your name")
                    .on_click(cx.listener(|this, _, _, cx| this.save_name(cx))),
            ))
            .child(field_row(
                "About",
                &self.about,
                text_button("profile-about", "Save", false)
                    .aria_label("Save your about text")
                    .on_click(cx.listener(|this, _, _, cx| this.save_about(cx))),
            ))
            .children(problem.map(|problem| {
                div()
                    .id("profile-problem")
                    .role(Role::Status)
                    .aria_label(problem)
                    .px(px(12.))
                    .text_size(text_px(12.5))
                    .text_color(themed_rgb(SECONDARY))
                    .child(problem)
            }))
    }
}

fn follow_field(
    field: &Entity<InputState>,
    shown: &SharedString,
    value: &SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    if field.read(cx).value() == *shown {
        field.update(cx, |field, cx| field.set_value(value.clone(), window, cx));
    }
}

fn field_row(label: &'static str, input: &Entity<InputState>, save: Stateful<Div>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(6.))
        .child(
            div()
                .w(px(64.))
                .flex_none()
                .font_weight(FontWeight::MEDIUM)
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .h(px(32.))
                .px(px(10.))
                .rounded(px(8.))
                .bg(themed_rgb(FIELD))
                .flex()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(Input::new(input).appearance(false)),
                ),
        )
        .child(save)
}
