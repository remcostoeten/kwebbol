use super::*;

impl Store {
    pub fn link(&self) -> Link {
        self.link
    }

    pub fn code_link(&self) -> &CodeLink {
        &self.code_link
    }

    /**
     * @name request_link_code
     * @description Asks WhatsApp for a code that links Kwebbol to the phone with this number.
     *
     * @example
     * store.request_link_code("31612345678".into(), cx);
     */
    pub fn request_link_code(&mut self, number: String, cx: &mut Context<Self>) {
        self.set_code_link(CodeLink::Requesting);
        self.bridge.send(Command::LinkWithPhone { number });
        self.changed(cx);
    }

    /**
     * @name cancel_link_code
     * @description Drops the linking code and connects again, so there is a fresh QR code to scan.
     *
     * @example
     * store.cancel_link_code(cx);
     */
    pub fn cancel_link_code(&mut self, cx: &mut Context<Self>) {
        if self.code_link != CodeLink::Idle {
            self.set_code_link(CodeLink::Idle);
            self.qr = None;
            self.bridge.send(Command::CancelPhoneLink);
            self.changed(cx);
        }
    }

    pub(super) fn set_code_link(&mut self, code_link: CodeLink) {
        self.code_link = code_link;
        self.code_turn = self.code_turn.wrapping_add(1);
    }

    // Some stream errors leave the connection open, so no reconnect clears their notice.
    pub(super) fn expire_trouble(&mut self, message: &SharedString, cx: &mut Context<Self>) {
        if matches!(self.link, Link::Online) && self.trouble.as_ref() == Some(message) {
            self.trouble = None;
            if self.error.as_ref() == Some(message) {
                self.error = None;
            }
            self.changed(cx);
        }
    }

    pub(super) fn fail_link_code(&mut self, problem: impl Into<SharedString>) {
        if matches!(self.code_link, CodeLink::Requesting | CodeLink::Shown(_)) {
            self.set_code_link(CodeLink::Failed(problem.into()));
        }
    }

    pub(super) fn show_link_code(&mut self, code: String, valid_for: Duration, cx: &mut Context<Self>) {
        if self.code_link != CodeLink::Requesting {
            return;
        }
        self.set_code_link(CodeLink::Shown(code.into()));
        let turn = self.code_turn;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(valid_for).await;
            this.update(cx, |store, cx| {
                if store.code_turn == turn {
                    store.fail_link_code("That code expired. Get a new one.");
                    store.changed(cx);
                }
            })
            .ok();
        })
        .detach();
    }
}
