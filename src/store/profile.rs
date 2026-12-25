use gpui_kit::{Context, SharedString};

use super::Store;
use crate::wa::{Command, ProfileAnswer, ProfileRequest};

#[derive(Default)]
pub struct Profile {
    pub about: Option<SharedString>,
    pub about_failed: bool,
    pub picture: Option<SharedString>,
}

impl Store {
    /**
     * @name profile
     * @description Your own about text and picture, as far as they are loaded.
     *
     * @example
     * let about = store.profile().about.clone();
     */
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /**
     * @name load_profile
     * @description Asks WhatsApp for your about text and picture.
     *
     * @example
     * store.load_profile(cx);
     */
    pub fn load_profile(&mut self, cx: &mut Context<Self>) {
        self.profile.about_failed = false;
        self.ask_profile(ProfileRequest::Load);
        cx.notify();
    }

    /**
     * @name set_name
     * @description Changes your name, here and on your phone. The old name returns when that fails.
     *
     * @example
     * store.set_name("Lotte".to_string(), cx);
     */
    pub fn set_name(&mut self, name: String, cx: &mut Context<Self>) {
        self.me = name.clone().into();
        self.ask_profile(ProfileRequest::Name(name));
        self.changed(cx);
    }

    /**
     * @name set_about
     * @description Changes your about text, where an empty text removes it.
     *
     * @example
     * store.set_about("At work".to_string(), cx);
     */
    pub fn set_about(&mut self, about: String, cx: &mut Context<Self>) {
        let previous = self.profile.about.replace(about.clone().into());
        self.ask_profile(ProfileRequest::About {
            about,
            previous: previous.map(|text| text.to_string()),
        });
        cx.notify();
    }

    /**
     * @name set_picture
     * @description Makes a square JPEG your profile picture.
     *
     * @example
     * store.set_picture(jpeg, cx);
     */
    pub fn set_picture(&mut self, jpeg: Vec<u8>, cx: &mut Context<Self>) {
        let previous = self.profile.picture.as_ref().map(|path| path.to_string());
        self.ask_profile(ProfileRequest::Picture { jpeg, previous });
        cx.notify();
    }

    /**
     * @name remove_picture
     * @description Removes your profile picture.
     *
     * @example
     * store.remove_picture(cx);
     */
    pub fn remove_picture(&mut self, cx: &mut Context<Self>) {
        let previous = self.profile.picture.take().map(|path| path.to_string());
        self.ask_profile(ProfileRequest::RemovePicture { previous });
        cx.notify();
    }

    pub(super) fn apply_profile(&mut self, answer: ProfileAnswer) {
        match answer {
            ProfileAnswer::Loaded(Some(about)) => {
                self.profile.about = Some(about.into());
                self.profile.about_failed = false;
            }
            ProfileAnswer::Loaded(None) => self.profile.about_failed = true,
            ProfileAnswer::About(about) => self.profile.about = about.map(SharedString::from),
            ProfileAnswer::Picture(path) => self.profile.picture = path.map(SharedString::from),
        }
    }

    fn ask_profile(&self, request: ProfileRequest) {
        self.bridge.send(Command::Profile(request));
    }
}
