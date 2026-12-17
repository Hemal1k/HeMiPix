//! The crop editor: a preview of the photo with a frame to drag – by its corners and edges, moved as a whole,
//! or drawn anew – free or in a fixed shape (1:1, 4:3, 3:2, 16:9, turned for upright shapes).
//! The frame is kept as fractions of the upright photo, so it fits the photo itself whatever the preview size.

use crate::convert::{CropRect, Preview};
use crate::i18n::tr;
use crate::theme::Palette;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ratio {
    Free,
    R1x1,
    R4x3,
    R3x2,
    R16x9,
}

impl Ratio {
    pub const ALL: [Ratio; 5] = [
        Ratio::Free,
        Ratio::R1x1,
        Ratio::R4x3,
        Ratio::R3x2,
        Ratio::R16x9,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Ratio::Free => tr("Free", "Volně"),
            Ratio::R1x1 => "1:1",
            Ratio::R4x3 => "4:3",
            Ratio::R3x2 => "3:2",
            Ratio::R16x9 => "16:9",
        }
    }

    /// The long side divided by the short one; None = free.
    fn value(self) -> Option<f32> {
        match self {
            Ratio::Free => None,
            Ratio::R1x1 => Some(1.0),
            Ratio::R4x3 => Some(4.0 / 3.0),
            Ratio::R3x2 => Some(1.5),
            Ratio::R16x9 => Some(16.0 / 9.0),
        }
    }
}

/// A rectangle in points, from the top left of the editor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    fn right(&self) -> f32 {
        self.x + self.w
    }
    fn bottom(&self) -> f32 {
        self.y + self.h
    }
    fn contains(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }
    fn clamp(&self, (x, y): (f32, f32)) -> (f32, f32) {
        (x.clamp(self.x, self.right()), y.clamp(self.y, self.bottom()))
    }
}

#[derive(Clone, Copy)]
enum Drag {
    /// A corner (both ±1) or an edge (one of them 0); the opposite side stays.
    Handle { hx: i8, hy: i8 },
    Move { start: (f32, f32), from: Rect },
    /// A new frame drawn from this point.
    New { anchor: (f32, f32) },
}

/// What the frame is dragged as (GPUI's drag and drop, so the pointer is followed also outside the editor).
#[derive(Clone)]
pub struct FrameDrag;

pub struct Editor {
    /// The photo in the list being cropped.
    pub idx: usize,
    /// Which loading of a preview this editor waits for (an older one that arrives late is ignored).
    pub generation: u64,
    pub image: Option<Arc<RenderImage>>,
    pub error: Option<String>,
    /// The size of the upright photo.
    pub full: (u32, u32),
    pub rect: CropRect,
    pub ratio: Ratio,
    /// The fixed shape stands upright (3:4 instead of 4:3).
    pub tall: bool,
    drag: Option<Drag>,
    /// The cursor where the pointer is (set while it moves over the editor).
    hover: CursorStyle,
    /// Where the editor is on the window (set while it is laid out).
    area: Rc<Cell<Bounds<Pixels>>>,
}

const FULL: CropRect = [0.0, 0.0, 1.0, 1.0];
/// The smallest frame, in points on the screen.
const MIN: f32 = 24.0;

impl Editor {
    pub fn new(idx: usize, generation: u64) -> Self {
        Editor {
            idx,
            generation,
            image: None,
            error: None,
            full: (0, 0),
            rect: FULL,
            ratio: Ratio::Free,
            tall: false,
            drag: None,
            hover: CursorStyle::Crosshair,
            area: Rc::new(Cell::new(Bounds::default())),
        }
    }

    pub fn loading(&self) -> bool {
        self.image.is_none() && self.error.is_none()
    }

    /// The preview arrived: shown with the frame the photo had (or the whole photo).
    pub fn loaded(&mut self, p: Preview, crop: Option<CropRect>) {
        let mut px = p.rgba;
        // GPUI keeps images as BGRA
        for c in px.as_chunks_mut::<4>().0 {
            c.swap(0, 2);
        }
        self.image = image::RgbaImage::from_raw(p.width, p.height, px)
            .map(|b| Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(b)])));
        if self.image.is_none() {
            self.error = Some(tr("The preview could not be shown.", "Náhled se nepodařilo zobrazit.").into());
        }
        self.full = p.full;
        self.tall = p.full.1 > p.full.0;
        self.rect = crop.unwrap_or(FULL);
        self.ratio = Ratio::Free;
        self.drag = None;
    }

    /// The width / height of the fixed shape in pixels; None = free.
    fn shape(&self) -> Option<f32> {
        self.ratio
            .value()
            .map(|v| if self.tall { 1.0 / v } else { v })
    }

    /// A new shape: the biggest frame of it around the middle of the present one.
    pub fn set_ratio(&mut self, ratio: Ratio) {
        self.ratio = ratio;
        let Some(r) = self.shape() else { return };
        let (w, h) = (self.full.0.max(1) as f32, self.full.1.max(1) as f32);
        let (mut pw, mut ph) = (w, w / r);
        if ph > h {
            ph = h;
            pw = h * r;
        }
        let (fw, fh) = (pw / w, ph / h);
        let (cx, cy) = (
            self.rect[0] + self.rect[2] / 2.0,
            self.rect[1] + self.rect[3] / 2.0,
        );
        let x = (cx - fw / 2.0).clamp(0.0, 1.0 - fw);
        let y = (cy - fh / 2.0).clamp(0.0, 1.0 - fh);
        self.rect = [x, y, fw, fh];
    }

    /// The fixed shape turned (landscape ↔ portrait).
    pub fn turn(&mut self) {
        self.tall = !self.tall;
        if self.ratio != Ratio::Free {
            self.set_ratio(self.ratio);
        }
    }

    /// The whole photo again.
    pub fn reset(&mut self) {
        self.rect = FULL;
        self.ratio = Ratio::Free;
    }

    /// What the photo gets: None when the frame is (almost) the whole photo.
    pub fn result(&self) -> Option<CropRect> {
        let whole = self.rect[0] < 0.001
            && self.rect[1] < 0.001
            && self.rect[2] > 0.999
            && self.rect[3] > 0.999;
        (!whole).then_some(self.rect)
    }

    /// The size of the cropped photo in pixels.
    pub fn pixels(&self) -> (u32, u32) {
        let (_, _, w, h) =
            crate::convert::crop_pixels(self.full.0.max(1), self.full.1.max(1), self.rect);
        (w, h)
    }

    /// The picture in the editor (12 points from its edges, as big as it fits).
    fn picture(&self) -> Rect {
        let area = self.area.get();
        let (aw, ah) = (f32::from(area.size.width), f32::from(area.size.height));
        let (w, h) = (self.full.0.max(1) as f32, self.full.1.max(1) as f32);
        let (rw, rh) = ((aw - 24.0).max(1.0), (ah - 24.0).max(1.0));
        let s = (rw / w).min(rh / h);
        Rect {
            x: 12.0 + (rw - w * s) / 2.0,
            y: 12.0 + (rh - h * s) / 2.0,
            w: w * s,
            h: h * s,
        }
    }

    fn to_screen(&self, img: Rect) -> Rect {
        let c = self.rect;
        Rect {
            x: img.x + c[0] * img.w,
            y: img.y + c[1] * img.h,
            w: c[2] * img.w,
            h: c[3] * img.h,
        }
    }

    /// A point of the window in points from the top left of the editor.
    fn local(&self, p: Point<Pixels>) -> (f32, f32) {
        let o = self.area.get().origin;
        (f32::from(p.x - o.x), f32::from(p.y - o.y))
    }

    /// Where the pointer is: a corner or an edge of the frame (±1 / 0), else None.
    fn hit(&self, pos: (f32, f32)) -> Option<(i8, i8)> {
        let frame = self.to_screen(self.picture());
        let corners = self.ratio == Ratio::Free;
        let near = |a: f32, b: f32| (a - b).abs() <= 12.0;
        let hx = if near(pos.0, frame.x) {
            -1
        } else if near(pos.0, frame.right()) {
            1
        } else {
            0
        };
        let hy = if near(pos.1, frame.y) {
            -1
        } else if near(pos.1, frame.bottom()) {
            1
        } else {
            0
        };
        let inside_x = pos.0 > frame.x - 12.0 && pos.0 < frame.right() + 12.0;
        let inside_y = pos.1 > frame.y - 12.0 && pos.1 < frame.bottom() + 12.0;
        match (hx, hy) {
            (0, 0) => None,
            (x, y) if x != 0 && y != 0 => Some((x, y)),
            // an edge: only for a free frame, and only along the frame
            (x, 0) if corners && inside_y => Some((x, 0)),
            (0, y) if corners && inside_x => Some((0, y)),
            _ => None,
        }
    }

    /// The pointer moved over the editor (no button): the cursor for what is under it. True when it changed.
    pub fn hover(&mut self, p: Point<Pixels>) -> bool {
        if self.image.is_none() || self.drag.is_some() {
            return false;
        }
        let pos = self.local(p);
        let frame = self.to_screen(self.picture());
        let c = match self.hit(pos) {
            Some((-1, -1)) | Some((1, 1)) => CursorStyle::ResizeUpLeftDownRight,
            Some((1, -1)) | Some((-1, 1)) => CursorStyle::ResizeUpRightDownLeft,
            Some((_, 0)) => CursorStyle::ResizeLeftRight,
            Some((0, _)) => CursorStyle::ResizeUpDown,
            _ if frame.contains(pos) => CursorStyle::OpenHand,
            _ => CursorStyle::Crosshair,
        };
        let changed = c != self.hover;
        self.hover = c;
        changed
    }

    /// The button went down: what a drag from here does.
    pub fn press(&mut self, p: Point<Pixels>) {
        if self.image.is_none() {
            return;
        }
        let pos = self.local(p);
        let img = self.picture();
        let frame = self.to_screen(img);
        self.drag = Some(match self.hit(pos) {
            Some((hx, hy)) => Drag::Handle { hx, hy },
            None if frame.contains(pos) => Drag::Move { start: pos, from: frame },
            None => Drag::New { anchor: img.clamp(pos) },
        });
        if matches!(self.drag, Some(Drag::Move { .. })) {
            self.hover = CursorStyle::ClosedHand;
        }
    }

    pub fn release(&mut self) {
        self.drag = None;
    }

    /// The pointer moved with the button down: the frame follows.
    pub fn dragged(&mut self, p: Point<Pixels>) {
        let Some(drag) = self.drag else { return };
        let pos = self.local(p);
        let img = self.picture();
        let frame = self.to_screen(img);
        let shape = self.shape();
        let next = match drag {
            Drag::Move { start, from } => {
                let dx = (pos.0 - start.0).clamp(img.x - from.x, img.right() - from.right());
                let dy = (pos.1 - start.1).clamp(img.y - from.y, img.bottom() - from.bottom());
                Rect { x: from.x + dx, y: from.y + dy, ..from }
            }
            Drag::New { anchor } => from_anchor(anchor, pos, img, shape),
            Drag::Handle { hx, hy } if hx != 0 && hy != 0 => {
                let anchor = (
                    if hx < 0 { frame.right() } else { frame.x },
                    if hy < 0 { frame.bottom() } else { frame.y },
                );
                from_anchor(anchor, pos, img, shape)
            }
            Drag::Handle { hx, hy } => {
                let (mut l, mut t, mut r, mut b) = (frame.x, frame.y, frame.right(), frame.bottom());
                // min never above max (f32::clamp would panic): a frame narrower than MIN – a very narrow
                // picture, or a window made smaller – just stays inside the picture
                match (hx, hy) {
                    (-1, _) => l = pos.0.clamp(img.x, (r - MIN).max(img.x)),
                    (1, _) => r = pos.0.clamp((l + MIN).min(img.right()), img.right()),
                    (_, -1) => t = pos.1.clamp(img.y, (b - MIN).max(img.y)),
                    _ => b = pos.1.clamp((t + MIN).min(img.bottom()), img.bottom()),
                }
                Rect { x: l, y: t, w: r - l, h: b - t }
            }
        };
        self.rect = [
            ((next.x - img.x) / img.w).clamp(0.0, 1.0),
            ((next.y - img.y) / img.h).clamp(0.0, 1.0),
            (next.w / img.w).clamp(0.0, 1.0),
            (next.h / img.h).clamp(0.0, 1.0),
        ];
    }

    /// The preview with the frame, in the whole space given (the mouse is handled by the window: press / dragged /
    /// release / hover).
    pub fn view(&self, p: &Palette) -> Div {
        let area = self.area.clone();
        let mut out = div()
            .relative()
            .size_full()
            .overflow_hidden()
            .cursor(self.hover)
            .child(canvas(move |b, _, _| area.set(b), |_, _, _, _| {}).absolute().inset_0());
        let Some(image) = &self.image else {
            return out.flex().items_center().justify_center().child(match &self.error {
                Some(e) => crate::ui::text(e.clone(), 14.0, p.critical).into_any_element(),
                None => crate::ui::spinner(p, 28.0).into_any_element(),
            });
        };
        let img = self.picture();
        let frame = self.to_screen(img);
        let place = |r: Rect| div().absolute().left(px(r.x)).top(px(r.y)).w(px(r.w)).h(px(r.h));
        out = out.child(place(img).child(gpui_kit::img(image.clone()).size_full()));
        // the outside darkened, the frame, the thirds and the handles
        let shade = rgba(0x00000096);
        for r in [
            Rect { x: img.x, y: img.y, w: img.w, h: frame.y - img.y },
            Rect { x: img.x, y: frame.bottom(), w: img.w, h: img.bottom() - frame.bottom() },
            Rect { x: img.x, y: frame.y, w: frame.x - img.x, h: frame.h },
            Rect { x: frame.right(), y: frame.y, w: img.right() - frame.right(), h: frame.h },
        ] {
            out = out.child(place(r).bg(shade));
        }
        let thin = rgba(0xFFFFFF5A);
        for k in [1.0 / 3.0, 2.0 / 3.0] {
            out = out
                .child(place(Rect { x: frame.x + frame.w * k, y: frame.y, w: 1.0, h: frame.h }).bg(thin))
                .child(place(Rect { x: frame.x, y: frame.y + frame.h * k, w: frame.w, h: 1.0 }).bg(thin));
        }
        out = out.child(place(frame).border_1().border_color(rgb(0xFFFFFF)));
        // corner brackets as in the Photos app of Windows, just inside the frame, so the edge of the photo never cuts them
        let (len, thick) = (18.0_f32.min(frame.w / 2.0).min(frame.h / 2.0), 4.0);
        let white = rgb(0xFFFFFF);
        let (l, t, r, b) = (frame.x, frame.y, frame.right() - thick, frame.bottom() - thick);
        for (x, y, w, h) in [
            (l, t, len, thick),
            (l, t, thick, len),
            (frame.right() - len, t, len, thick),
            (r, t, thick, len),
            (l, b, len, thick),
            (l, frame.bottom() - len, thick, len),
            (frame.right() - len, b, len, thick),
            (r, frame.bottom() - len, thick, len),
        ] {
            out = out.child(place(Rect { x, y, w, h }).bg(white));
        }
        if self.ratio == Ratio::Free {
            let (cx, cy) = (frame.x + frame.w / 2.0, frame.y + frame.h / 2.0);
            for (x, y, w, h) in [
                (cx - 9.0, t, 18.0, thick),
                (cx - 9.0, b, 18.0, thick),
                (l, cy - 9.0, thick, 18.0),
                (r, cy - 9.0, thick, 18.0),
            ] {
                out = out.child(place(Rect { x, y, w, h }).bg(white));
            }
        }
        out
    }
}

/// A frame from a fixed corner to the pointer, inside the picture, of the shape when one is set.
fn from_anchor(anchor: (f32, f32), pointer: (f32, f32), img: Rect, shape: Option<f32>) -> Rect {
    let sx = if pointer.0 >= anchor.0 { 1.0 } else { -1.0 };
    let sy = if pointer.1 >= anchor.1 { 1.0 } else { -1.0 };
    let max_w = if sx > 0.0 { img.right() - anchor.0 } else { anchor.0 - img.x }.max(1.0);
    let max_h = if sy > 0.0 { img.bottom() - anchor.1 } else { anchor.1 - img.y }.max(1.0);
    let mut w = (pointer.0 - anchor.0).abs().clamp(MIN.min(max_w), max_w);
    let mut h = (pointer.1 - anchor.1).abs().clamp(MIN.min(max_h), max_h);
    if let Some(r) = shape {
        if w / h > r {
            h = w / r;
        } else {
            w = h * r;
        }
        if w > max_w {
            w = max_w;
            h = w / r;
        }
        if h > max_h {
            h = max_h;
            w = h * r;
        }
    }
    let x = if sx > 0.0 { anchor.0 } else { anchor.0 - w };
    let y = if sy > 0.0 { anchor.1 } else { anchor.1 - h };
    Rect { x, y, w, h }
}
