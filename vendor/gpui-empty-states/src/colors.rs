use gpui::{Rgba, WindowAppearance, rgb};

/// The palette of an [`EmptyState`](crate::EmptyState). Matches the `--es-*` tokens of the React component.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EmptyStateColors {
    /// The page behind the empty state, also the label color of primary buttons.
    pub background: Rgba,
    /// Titles, illustration lines and primary buttons.
    pub foreground: Rgba,
    /// Descriptions, the help link and guide icons.
    pub muted: Rgba,
    /// Secondary button and guide card outlines.
    pub border: Rgba,
    /// Faces of the illustrations and secondary buttons. Defaults to the background.
    pub surface: Rgba,
}

impl EmptyStateColors {
    /// A palette from four colors, with the surface set to the background.
    pub fn new(
        background: impl Into<Rgba>,
        foreground: impl Into<Rgba>,
        muted: impl Into<Rgba>,
        border: impl Into<Rgba>,
    ) -> Self {
        let background = background.into();
        Self {
            background,
            foreground: foreground.into(),
            muted: muted.into(),
            border: border.into(),
            surface: background,
        }
    }

    /// Sets a surface color that differs from the background, such as a card.
    pub fn surface(mut self, surface: impl Into<Rgba>) -> Self {
        self.surface = surface.into();
        self
    }

    /// The default light palette.
    pub fn light() -> Self {
        Self::new(rgb(0xfafafa), rgb(0x0a0a0a), rgb(0x6b6b6b), rgb(0xd9d9d9))
    }

    /// The default dark palette.
    pub fn dark() -> Self {
        Self::new(rgb(0x0a0a0a), rgb(0xededed), rgb(0x8a8a8a), rgb(0x262626))
    }

    /// The light or the dark palette, following a window appearance.
    pub fn for_appearance(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::dark(),
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::light(),
        }
    }
}

pub(crate) fn mix(color: Rgba, base: Rgba, amount: f32) -> Rgba {
    Rgba {
        r: color.r * amount + base.r * (1. - amount),
        g: color.g * amount + base.g * (1. - amount),
        b: color.b * amount + base.b * (1. - amount),
        a: color.a * amount + base.a * (1. - amount),
    }
}
