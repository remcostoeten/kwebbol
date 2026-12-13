use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::link_preview::{first_link, load};
use crate::model::{ChatId, LinkPreview};
use crate::palette::px;
use crate::palette::*;
use crate::ui::parts::icon_button;

const TYPING_PAUSE: Duration = Duration::from_millis(600);
const KEPT: usize = 16;

pub struct LinkPreviewRemoved;

#[derive(Default)]
pub struct LinkPreviewBar {
    chat: Option<ChatId>,
    link: Option<SharedString>,
    found: HashMap<SharedString, LinkPreview>,
    removed: HashSet<(ChatId, SharedString)>,
    loading: Option<Task<()>>,
}

impl EventEmitter<LinkPreviewRemoved> for LinkPreviewBar {}

impl LinkPreviewBar {
    pub fn follow(&mut self, chat: Option<ChatId>, text: &str, cx: &mut Context<Self>) {
        let link = first_link(text).map(|link| SharedString::from(link.to_string()));
        if self.chat == chat && self.link == link {
            return;
        }
        self.loading = None;
        self.chat = chat;
        self.link = link;
        cx.notify();
        let (Some(chat), Some(link)) = (self.chat.clone(), self.link.clone()) else {
            return;
        };
        if self.found.contains_key(&link) || self.removed.contains(&(chat, link.clone())) {
            return;
        }
        self.loading = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            let address = link.clone();
            let loaded = cx
                .background_executor()
                .spawn(async move { load(&address) })
                .await;
            let Some(preview) = loaded else {
                return;
            };
            this.update(cx, |this, cx| {
                if this.found.len() >= KEPT {
                    this.found.clear();
                }
                this.found.insert(link, preview);
                cx.notify();
            })
            .ok();
        }));
    }

    fn shown(&self) -> Option<&LinkPreview> {
        let (chat, link) = (self.chat.as_ref()?, self.link.as_ref()?);
        if self.removed.contains(&(chat.clone(), link.clone())) {
            return None;
        }
        self.found.get(link)
    }

    pub fn take(&mut self, text: &str) -> Option<LinkPreview> {
        let preview = self
            .shown()
            .filter(|_| first_link(text) == self.link.as_deref())
            .cloned();
        self.removed
            .retain(|(chat, _)| Some(chat) != self.chat.as_ref());
        if let Some(link) = &self.link {
            self.found.remove(link);
        }
        preview
    }

    pub fn remove(&mut self, cx: &mut Context<Self>) -> bool {
        if self.shown().is_none() {
            return false;
        }
        if let (Some(chat), Some(link)) = (self.chat.clone(), self.link.clone()) {
            self.removed.insert((chat, link));
        }
        cx.emit(LinkPreviewRemoved);
        cx.notify();
        true
    }
}

impl Render for LinkPreviewBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = self.shown().cloned().map(|preview| {
            let LinkPreview {
                title,
                description,
                domain,
                thumb,
            } = preview;
            div()
                .id("link-preview")
                .role(Role::Group)
                .aria_label(format!("Link preview: {title}, {domain}"))
                .flex()
                .items_center()
                .gap(px(10.))
                .mb(px(6.))
                .px(px(12.))
                .py(px(6.))
                .rounded(px(8.))
                .bg(themed_rgb(BAND))
                .children(thumb.map(|thumb| {
                    div()
                        .size(px(40.))
                        .flex_none()
                        .rounded(px(6.))
                        .overflow_hidden()
                        .bg(themed_rgb(FILE_ICON))
                        .child(img(thumb).size_full().object_fit(ObjectFit::Cover))
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(text_px(12.5))
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .when(!description.is_empty(), |el| {
                            el.child(
                                div()
                                    .truncate()
                                    .text_color(themed_rgb(SECONDARY))
                                    .child(description),
                            )
                        })
                        .child(
                            div()
                                .truncate()
                                .text_size(text_px(11.5))
                                .text_color(themed_rgb(tertiary()))
                                .child(domain),
                        ),
                )
                .child(
                    icon_button("link-preview-remove", "close", 15., false)
                        .aria_label("Remove link preview")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.remove(cx);
                        })),
                )
        });
        div().children(bar)
    }
}
