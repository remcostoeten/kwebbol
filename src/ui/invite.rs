use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::model::{initials, tint_for};
use crate::palette::px;
use crate::palette::*;
use crate::store::{InviteStep, Store};
use crate::ui::attach::{CardClosed, SheetText, card_sheet};
use crate::ui::parts::avatar;

pub struct GroupJoined {
    pub jid: String,
    pub name: String,
}

pub struct InviteSheet {
    store: Entity<Store>,
    joined: bool,
    focus: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<CardClosed> for InviteSheet {}

impl EventEmitter<GroupJoined> for InviteSheet {}

impl InviteSheet {
    pub fn new(
        store: Entity<Store>,
        code: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.observe(&store, |this, _, cx| this.follow(cx));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        store.update(cx, |store, cx| store.look_up_invite(code, cx));
        Self {
            store,
            joined: false,
            focus,
            _subscription: subscription,
        }
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.joined {
            return;
        }
        let Some(invite) = self.store.read(cx).invite() else {
            return;
        };
        let InviteStep::Joined(jid) = &invite.step else {
            return;
        };
        let event = GroupJoined {
            jid: jid.to_string(),
            name: invite
                .group
                .as_ref()
                .map(|group| group.name.to_string())
                .unwrap_or_default(),
        };
        self.joined = true;
        cx.emit(event);
    }

    fn join(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.join_group(cx));
    }
}

impl Render for InviteSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (group, step) = match self.store.read(cx).invite() {
            Some(invite) => (invite.group.clone(), invite.step.clone()),
            None => (None, InviteStep::Looking),
        };
        let note: SharedString = match &step {
            InviteStep::Joining | InviteStep::Joined(_) => "Joining…".into(),
            InviteStep::Requested => "Request sent. An admin has to let you in.".into(),
            InviteStep::Failed(problem) => (*problem).into(),
            InviteStep::Looking | InviteStep::Ready => SharedString::default(),
        };
        let ready = group.is_some() && step == InviteStep::Ready;
        let body = div()
            .min_h(px(64.))
            .px(px(4.))
            .flex()
            .items_center()
            .gap(px(12.))
            .when(group.is_none() && step == InviteStep::Looking, |el| {
                el.child(
                    div()
                        .text_color(themed_rgb(tertiary()))
                        .child("Looking up the group…"),
                )
            })
            .when_some(group, |el, group| {
                let members = if group.members == 1 {
                    "1 member".to_string()
                } else {
                    format!("{} members", group.members)
                };
                el.child(avatar(initials(&group.name), tint_for(&group.name), 48.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(group.name.clone()),
                            )
                            .child(div().text_color(themed_rgb(tertiary())).child(members)),
                    )
            })
            .into_any_element();
        let text = SheetText {
            title: "Group invite",
            note,
            send: "Join group",
            ready,
        };
        card_sheet(text, &self.focus, body, Self::join, cx)
    }
}
