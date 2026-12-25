use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{App, EntityId, RenderImage, SharedString, Window};
use image::imageops::FilterType;
use image::{DynamicImage, Frame, ImageDecoder, ImageReader};

const RETRY_AFTER: Duration = Duration::from_secs(15);
const MAX_DECODED_BYTES: u64 = 160 << 20;
const PROFILE_SIDE: u32 = 640;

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
    Failed(Vec<EntityId>),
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
            Some(Slot::Loading(views) | Slot::Failed(views)) => {
                if !views.contains(&view) {
                    views.push(view);
                }
                Found::Waiting
            }
            None => {
                self.slots.insert(key.clone(), Slot::Loading(vec![view]));
                Found::Missing
            }
        }
    }

    fn finish(&mut self, key: &Key, loaded: Option<(Arc<RenderImage>, usize)>) -> Vec<EntityId> {
        let views = match self.slots.remove(key) {
            Some(Slot::Loading(views)) => views,
            _ => Vec::new(),
        };
        let slot = match loaded {
            Some((image, bytes)) => Slot::Ready {
                image,
                bytes,
                used: self.clock,
            },
            None => Slot::Failed(views.clone()),
        };
        self.slots.insert(key.clone(), slot);
        views
    }

    fn forget_failed(&mut self, key: &Key) -> Vec<EntityId> {
        match self.slots.remove(key) {
            Some(Slot::Failed(views)) => views,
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
 * @description A cached media file, scaled down to the size it is shown at. Returns None while it loads in the background and redraws the view when it is ready. A file that could not be loaded is tried again after a short wait.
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
        let failed = loaded.is_none();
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
        if failed {
            cx.background_executor().timer(RETRY_AFTER).await;
            cx.update(|cx| {
                for view in IMAGES.with_borrow_mut(|images| images.forget_failed(&key)) {
                    cx.notify(view);
                }
            });
        }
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
 * @description Decodes a photo upright and scales it down until neither side is longer than the limit. A photo that would take more than 160 MiB to decode is refused.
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
    if decoder.total_bytes() > MAX_DECODED_BYTES {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    if image.width().max(image.height()) > longest_side {
        image = image.thumbnail(longest_side, longest_side);
    }
    image.apply_orientation(orientation);
    Some(image)
}

/**
 * @name profile_picture
 * @description Cuts a photo to a square around its middle, at most 640 pixels wide, as the JPEG WhatsApp takes for a profile picture. Gives nothing for what is not a photo.
 *
 * @example
 * let jpeg = profile_picture(&std::fs::read("photo.png")?);
 */
pub fn profile_picture(data: &[u8]) -> Option<Vec<u8>> {
    let image = decode(data, 2560)?;
    let side = image.width().min(image.height()).min(PROFILE_SIDE);
    let square = image
        .resize_to_fill(side, side, FilterType::Lanczos3)
        .to_rgb8();
    let mut jpeg = Cursor::new(Vec::new());
    square.write_to(&mut jpeg, image::ImageFormat::Jpeg).ok()?;
    Some(jpeg.into_inner())
}
