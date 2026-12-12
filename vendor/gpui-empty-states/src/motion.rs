use std::time::Duration;

use gpui::{
    Animation, AnimationExt, Div, ElementId, IntoElement, ParentElement, Styled, Transformation,
    div, point, px, radians, size, svg,
};

use crate::colors::{EmptyStateColors, mix};
use crate::illustrations::Illustration;

const CLOCK: f32 = 3_600_000.;

/// The looping motion of an illustration, set with [`EmptyState::looping`](crate::EmptyState::looping).
///
/// Records and Projects move differently per variant. The other illustrations have one loop and play it for every variant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum IllustrationLoop {
    /// The layers rise and settle one after another.
    #[default]
    Float,
    /// The layers slide apart and back.
    Spread,
    /// The layers fade one after another.
    Pulse,
}

pub(crate) enum Ease {
    Linear,
    Bezier(f32, f32, f32, f32),
    Steps(u32, bool),
}

pub(crate) struct Key {
    pub at: f32,
    pub ease: Ease,
    pub value: [f32; 2],
}

pub(crate) struct Track {
    pub duration: f32,
    pub delay: f32,
    pub origin: [f32; 2],
    pub translate: &'static [Key],
    pub scale: &'static [Key],
    pub rotate: &'static [Key],
    pub opacity: &'static [Key],
}

pub(crate) struct Mask {
    pub level: u8,
    pub tracks: &'static [usize],
    pub svg: &'static str,
}

pub(crate) struct Motion {
    pub view: [f32; 2],
    pub tracks: &'static [Track],
    pub masks: &'static [Mask],
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    translate: [f32; 2],
    scale: [f32; 2],
    rotate: f32,
    origin: [f32; 2],
    opacity: f32,
}

fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let at = |a: f32, b: f32, t: f32| {
        3. * (1. - t).powi(2) * t * a + 3. * (1. - t) * t.powi(2) * b + t.powi(3)
    };
    let (mut low, mut high) = (0., 1.);
    for _ in 0..16 {
        let mid = (low + high) / 2.;
        if at(x1, x2, mid) < x {
            low = mid;
        } else {
            high = mid;
        }
    }
    at(y1, y2, (low + high) / 2.)
}

impl Ease {
    fn apply(&self, t: f32) -> f32 {
        match *self {
            Self::Linear => t,
            Self::Bezier(x1, y1, x2, y2) => bezier(x1, y1, x2, y2, t),
            Self::Steps(count, start) => {
                let count = count as f32;
                let step = if start {
                    (t * count).floor() + 1.
                } else {
                    (t * count).floor()
                };
                (step / count).min(1.)
            }
        }
    }
}

fn sample(keys: &[Key], progress: f32) -> Option<[f32; 2]> {
    let next = keys.iter().position(|key| key.at > progress);
    let (from, to) = match next {
        Some(0) => return keys.first().map(|key| key.value),
        Some(index) => (&keys[index - 1], &keys[index]),
        None => return keys.last().map(|key| key.value),
    };
    let t = from.ease.apply((progress - from.at) / (to.at - from.at));
    Some([
        from.value[0] + (to.value[0] - from.value[0]) * t,
        from.value[1] + (to.value[1] - from.value[1]) * t,
    ])
}

fn pose(motion: &Motion, mask: &Mask, time: f32) -> Pose {
    let mut pose = Pose {
        translate: [0., 0.],
        scale: [1., 1.],
        rotate: 0.,
        origin: [0., 0.],
        opacity: 1.,
    };
    for track in mask.tracks.iter().map(|&index| &motion.tracks[index]) {
        let progress = ((time - track.delay) / track.duration).max(0.).fract();
        if let Some([x, y]) = sample(track.translate, progress) {
            pose.translate[0] += x;
            pose.translate[1] += y;
        }
        if let Some([value, _]) = sample(track.opacity, progress) {
            pose.opacity *= value;
        }
        if let Some(scale) = sample(track.scale, progress) {
            pose.scale = scale;
            pose.origin = track.origin;
        }
        if let Some([degrees, _]) = sample(track.rotate, progress) {
            pose.rotate = degrees.to_radians();
            pose.origin = track.origin;
        }
    }
    pose
}

fn transformation(pose: Pose, view: [f32; 2], unit: f32) -> Transformation {
    let arm = [
        (pose.origin[0] - view[0] / 2.) * unit,
        (pose.origin[1] - view[1] / 2.) * unit,
    ];
    let scaled = [arm[0] * pose.scale[0], arm[1] * pose.scale[1]];
    let (sin, cos) = pose.rotate.sin_cos();
    let turned = [
        scaled[0] * cos - scaled[1] * sin,
        scaled[0] * sin + scaled[1] * cos,
    ];
    Transformation::scale(size(pose.scale[0], pose.scale[1]))
        .with_rotation(radians(pose.rotate))
        .with_translation(point(
            px(pose.translate[0] * unit + arm[0] - turned[0]),
            px(pose.translate[1] * unit + arm[1] - turned[1]),
        ))
}

#[derive(Clone, Copy)]
pub(crate) struct Pace {
    pub scale: f32,
    pub speed: f32,
}

pub(crate) fn looped(
    illustration: Illustration,
    kind: IllustrationLoop,
    colors: &EmptyStateColors,
    root: &ElementId,
    pace: Pace,
) -> Div {
    let motion = illustration.motion(kind);
    let (w, h) = illustration.size();
    let (w, h) = (w * pace.scale, h * pace.scale);
    let unit = (w / motion.view[0]).min(h / motion.view[1]);
    let (fit_w, fit_h) = (motion.view[0] * unit, motion.view[1] * unit);
    let parts = motion.masks.iter().enumerate().map(|(index, mask)| {
        let base = svg()
            .data(mask.svg.as_bytes())
            .absolute()
            .left(px((w - fit_w) / 2.))
            .top(px((h - fit_h) / 2.))
            .w(px(fit_w))
            .h(px(fit_h))
            .text_color(mix(
                colors.foreground,
                colors.surface,
                f32::from(mask.level) / 255.,
            ));
        if mask.tracks.is_empty() {
            return base.into_any_element();
        }
        base.with_animation(
            ElementId::Name(format!("{root}-loop-{index}").into()),
            Animation::new(Duration::from_millis(CLOCK as u64)).repeat(),
            move |svg, delta| {
                let pose = pose(motion, mask, delta * CLOCK * pace.speed);
                svg.opacity(pose.opacity)
                    .with_transformation(transformation(pose, motion.view, unit))
            },
        )
        .into_any_element()
    });
    div()
        .relative()
        .flex_none()
        .w(px(w))
        .h(px(h))
        .children(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIFT: &[Key] = &[
        Key {
            at: 0.,
            ease: Ease::Linear,
            value: [0., 0.],
        },
        Key {
            at: 0.5,
            ease: Ease::Linear,
            value: [0., -3.],
        },
        Key {
            at: 1.,
            ease: Ease::Linear,
            value: [0., 0.],
        },
    ];

    #[test]
    fn samples_between_keys() {
        assert_eq!(sample(LIFT, 0.25), Some([0., -1.5]));
        assert_eq!(sample(LIFT, 0.5), Some([0., -3.]));
        assert_eq!(sample(LIFT, 1.), Some([0., 0.]));
        assert_eq!(sample(&[], 0.5), None);
    }

    #[test]
    fn steps_jump_at_the_start_or_the_end() {
        assert_eq!(Ease::Steps(4, true).apply(0.1), 0.25);
        assert_eq!(Ease::Steps(4, false).apply(0.1), 0.);
        assert_eq!(Ease::Steps(1, false).apply(0.99), 0.);
    }

    #[test]
    fn bezier_keeps_its_ends() {
        assert!(bezier(0.77, 0., 0.175, 1., 0.).abs() < 0.001);
        assert!((bezier(0.77, 0., 0.175, 1., 1.) - 1.).abs() < 0.001);
    }

    #[test]
    fn a_track_waits_for_its_delay() {
        static TRACKS: [Track; 1] = [Track {
            duration: 1000.,
            delay: 400.,
            origin: [0., 0.],
            translate: LIFT,
            scale: &[],
            rotate: &[],
            opacity: &[],
        }];
        let motion = Motion {
            view: [100., 100.],
            tracks: &TRACKS,
            masks: &[],
        };
        let mask = Mask {
            level: 255,
            tracks: &[0],
            svg: "",
        };
        assert_eq!(pose(&motion, &mask, 200.).translate, [0., 0.]);
        assert_eq!(pose(&motion, &mask, 900.).translate, [0., -3.]);
    }

    #[test]
    fn scaling_keeps_the_origin_in_place() {
        let pose = Pose {
            translate: [0., 0.],
            scale: [1., 0.5],
            rotate: 0.,
            origin: [50., 100.],
            opacity: 1.,
        };
        let moved = transformation(pose, [100., 100.], 2.);
        assert_eq!(
            moved,
            Transformation::scale(size(1., 0.5)).with_translation(point(px(0.), px(50.)))
        );
    }

    #[test]
    fn every_motion_has_masks_and_valid_tracks() {
        for illustration in Illustration::ALL {
            for kind in [
                IllustrationLoop::Float,
                IllustrationLoop::Spread,
                IllustrationLoop::Pulse,
            ] {
                let motion = illustration.motion(kind);
                assert!(!motion.masks.is_empty(), "{illustration:?} has no masks");
                for mask in motion.masks {
                    assert!(
                        mask.svg.starts_with("<svg"),
                        "{illustration:?} mask is not an svg"
                    );
                    assert!(
                        !mask.svg.contains("{{"),
                        "{illustration:?} mask has a color"
                    );
                    assert!(
                        mask.tracks.iter().all(|&index| index < motion.tracks.len()),
                        "{illustration:?} points at a missing track"
                    );
                }
            }
        }
    }
}
