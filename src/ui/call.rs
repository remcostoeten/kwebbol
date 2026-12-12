use std::time::Duration;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::model::{Call, CallPhase, duration, initials, tint_for};
use crate::palette::px;
use crate::palette::*;
use crate::store::Store;
use crate::ui::parts::{avatar, text_button};

const TICK: Duration = Duration::from_secs(1);

pub struct CallBar {
    store: Entity<Store>,
    ticker: Option<Task<()>>,
    _subscription: Subscription,
}

impl CallBar {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&store, |this, _, cx| {
            this.follow(cx);
            cx.notify();
        });
        Self {
            store,
            ticker: None,
            _subscription: subscription,
        }
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let connected = self
            .store
            .read(cx)
            .call()
            .is_some_and(|call| matches!(call.phase, CallPhase::Connected(_)));
        if !connected {
            self.ticker = None;
            return;
        }
        if self.ticker.is_some() {
            return;
        }
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
    }
}

fn phase_label(call: &Call) -> String {
    match &call.phase {
        CallPhase::Ringing { video: true, .. } => "Incoming video call, you can answer with audio only".to_string(),
        CallPhase::Ringing { .. } => "Incoming voice call".to_string(),
        CallPhase::Calling => "Calling…".to_string(),
        CallPhase::Connecting => "Connecting…".to_string(),
        CallPhase::Connected(since) if call.muted => {
            format!("{} · Muted", duration(since.elapsed().as_secs() as u32))
        }
        CallPhase::Connected(since) => duration(since.elapsed().as_secs() as u32),
    }
}

impl Render for CallBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let Some(call) = store.call().cloned() else {
            return div().into_any_element();
        };
        let name = store.chat_label(&call.chat);
        let ringing = matches!(call.phase, CallPhase::Ringing { .. });
        let connected = matches!(call.phase, CallPhase::Connected(_));
        let state = phase_label(&call);
        div()
            .px(px(8.))
            .pb(px(8.))
            .child(
                div()
                    .id("call")
                    .role(if ringing { Role::Alert } else { Role::Group })
                    .aria_label(format!("{state}, {name}"))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(14.))
                    .h(px(56.))
                    .rounded(px(10.))
                    .bg(themed_rgb(SHEET))
                    .child(avatar(initials(&name), tint_for(&call.chat), 34.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(name))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(text_px(12.5))
                                    .text_color(themed_rgb(SECONDARY))
                                    .child(state),
                            ),
                    )
                    .when(connected, |el| {
                        el.child(
                            text_button("call-mute", if call.muted { "Unmute" } else { "Mute" }, false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.store.update(cx, |store, cx| store.toggle_call_mute(cx));
                                }),
                            ),
                        )
                    })
                    .child(
                        text_button("call-end", if ringing { "Decline" } else { "Hang up" }, !ringing).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.store.update(cx, |store, cx| store.end_call(cx));
                            }),
                        ),
                    )
                    .when(ringing, |el| {
                        el.child(text_button("call-answer", "Answer", true).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.store.update(cx, |store, cx| store.answer_call(cx));
                            },
                        )))
                    }),
            )
            .into_any_element()
    }
}
