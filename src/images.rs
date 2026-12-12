use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use gpui_kit::{App, EntityId, RenderImage, SharedString, Window};
use image::{DynamicImage, Frame, ImageDecoder, ImageReader};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Fit {
    Avatar,
    Bubble,
    Full,
}

impl Fit {
    fn longest_side(self) -> u32 {
        match self {
            Fit::Avatar => 128,
            Fit::Bubble => 800,
            Fit::Full => 2560,
        }
    }

    fn budget(self) -> usize {
        match self {
            Fit::Avatar => 32 << 20,
            Fit::Bubble => 96 << 20,
            Fit::Full => 64 << 20,
        }
    }
}

type Key = (SharedString, Fit);

enum Slot {
    Loading(Vec<EntityId>),
    Ready {
        image: Arc<RenderImage>,
        bytes: usize,
        used: u64,
    },
    Failed,
}

#[derive(Default)]
struct Images {
    slots: HashMap<Key, Slot>,
    clock: u64,
}

thread_local! {
    static IMAGES: RefCell<Images> = RefCell::default();
}

enum Found {
    Ready(Arc<RenderImage>),
    Waiting,
    Missing,
}

impl Images {
    fn find(&mut self, key: &Key, view: EntityId) -> Found {
        self.clock += 1;
        match self.slots.get_mut(key) {
            Some(Slot::Ready { image, used, .. }) => {
                *used = self.clock;
                Found::Ready(image.clone())
            }
            Some(Slot::Loading(views)) => {
                if !views.contains(&view) {
                    views.push(view);
                }
                Found::Waiting
            }
            Some(Slot::Failed) => Found::Waiting,
            None => {
                self.slots.insert(key.clone(), Slot::Loading(vec![view]));
                Found::Missing
            }
        }
    }

    fn finish(&mut self, key: &Key, loaded: Option<(Arc<RenderImage>, usize)>) -> Vec<EntityId> {
        let slot = match loaded {
            Some((image, bytes)) => Slot::Ready {
                image,
                bytes,
                used: self.clock,
            },
            None => Slot::Failed,
        };
        match self.slots.insert(key.clone(), slot) {
            Some(Slot::Loading(views)) => views,
            _ => Vec::new(),
        }
    }

    fn evict(&mut self, newest: &Key) -> Vec<Arc<RenderImage>> {
        let fit = newest.1;
        let mut held: Vec<(u64, usize, Key)> = self
            .slots
            .iter()
            .filter_map(|(key, slot)| match slot {
                Slot::Ready { bytes, used, .. } if key.1 == fit => Some((*used, *bytes, key.clone())),
                _ => None,
            })
            .collect();
        let mut total: usize = held.iter().map(|(_, bytes, _)| bytes).sum();
        if total <= fit.budget() {
            return Vec::new();
        }
        held.sort_unstable_by_key(|(used, _, _)| *used);
        let mut dropped = Vec::new();
        for (_, bytes, key) in held {
            if total <= fit.budget() {
                break;
            }
            if key == *newest {
                continue;
            }
            if let Some(Slot::Ready { image, .. }) = self.slots.remove(&key) {
                total -= bytes;
                dropped.push(image);
            }
        }
        dropped
    }
}

/**
 * @name picture
 * @description A cached media file, scaled down to the size it is shown at. Returns None while it loads in the background and redraws the view when it is ready.
 *
 * @example
 * let photo = picture(&path, Fit::Bubble, window, cx);
 */
pub fn picture(path: &SharedString, fit: Fit, window: &Window, cx: &mut App) -> Option<Arc<RenderImage>> {
    let key = (path.clone(), fit);
    match IMAGES.with_borrow_mut(|images| images.find(&key, window.current_view())) {
        Found::Ready(image) => return Some(image),
        Found::Waiting => return None,
        Found::Missing => {}
    }
    let path = path.clone();
    cx.spawn(async move |cx| {
        let loaded = cx
            .background_executor()
            .spawn(async move { load(Path::new(path.as_ref()), fit) })
            .await;
        cx.update(|cx| {
            let (views, dropped) =
                IMAGES.with_borrow_mut(|images| (images.finish(&key, loaded), images.evict(&key)));
            for image in dropped {
                cx.drop_image(image, None);
            }
            for view in views {
                cx.notify(view);
            }
        });
    })
    .detach();
    None
}

fn load(path: &Path, fit: Fit) -> Option<(Arc<RenderImage>, usize)> {
    let key = crate::security::data_key().ok()?;
    let data = crate::security::read_media_file(path, &key).ok()?;
    let mut pixels = decode(&data, fit.longest_side())?.into_rgba8();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let bytes = pixels.len();
    Some((Arc::new(RenderImage::new(vec![Frame::new(pixels)])), bytes))
}

/**
 * @name decode
 * @description Decodes a photo upright and scales it down until neither side is longer than the limit.
 *
 * @example
 * let photo = decode(&std::fs::read("photo.jpg")?, 800);
 */
pub fn decode(data: &[u8], longest_side: u32) -> Option<DynamicImage> {
    let mut decoder = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let orientation = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    if image.width().max(image.height()) > longest_side {
        image = image.thumbnail(longest_side, longest_side);
    }
    image.apply_orientation(orientation);
    Some(image)
}
