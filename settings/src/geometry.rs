//! Window geometry (explicit {x, y, width, height}) + screen validation.

use serde::{Deserialize, Serialize};

/// Window geometry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)] // a table with only some of them is filled from the default
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Default for WindowGeometry {
    fn default() -> Self {
        Self {
            x: 100,
            y: 100,
            width: 1280,
            height: 720,
        }
    }
}

/// A screen rectangle (from the GUI layer).
#[derive(Debug, Clone, Copy)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl ScreenRect {
    fn rect(self) -> Rect {
        Rect::new(self.x, self.y, to_i32(self.width), to_i32(self.height))
    }
}

/// Convert a size to a signed coordinate, saturating rather than wrapping.
fn to_i32(value: u32) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

/// A rectangle (manual, to avoid an extra dependency).
#[derive(Debug, Clone, Copy)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Rect {
    fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    fn left(self) -> i32 {
        self.x
    }
    fn right(self) -> i32 {
        self.x.saturating_add(self.w)
    }
    fn top(self) -> i32 {
        self.y
    }
    fn bottom(self) -> i32 {
        self.y.saturating_add(self.h)
    }
    fn intersects(self, other: Rect) -> bool {
        self.left() < other.right()
            && self.right() > other.left()
            && self.top() < other.bottom()
            && self.bottom() > other.top()
    }
    fn width(self) -> i32 {
        self.w
    }
    fn height(self) -> i32 {
        self.h
    }
}

/// Validate and (if needed) correct window geometry against the available screens.
///
/// Rules:
/// - If the geometry intersects any screen, use it (clamped to that screen).
/// - Otherwise, center it on the first screen.
///
/// This is called by the GUI layer when the window is created / restored.
pub fn validate_geometry(geom: &WindowGeometry, screens: &[ScreenRect]) -> WindowGeometry {
    if screens.is_empty() {
        return geom.clone();
    }
    let geom_rect = Rect::new(geom.x, geom.y, to_i32(geom.width), to_i32(geom.height));
    for screen in screens {
        if geom_rect.intersects(screen.rect()) {
            return clamp_to_screen(geom, screen.rect());
        }
    }
    // Not on any screen — center on the first screen.
    center_on_screen(geom, screens[0].rect())
}

fn clamp_to_screen(geom: &WindowGeometry, screen: Rect) -> WindowGeometry {
    let mut g = geom.clone();
    // Clamp position so the window is within the screen.
    let max_x = screen.right().saturating_sub(to_i32(g.width));
    let max_y = screen.bottom().saturating_sub(to_i32(g.height));
    if g.x < screen.left() {
        g.x = screen.left();
    } else if g.x > max_x {
        g.x = max_x;
    }
    if g.y < screen.top() {
        g.y = screen.top();
    } else if g.y > max_y {
        g.y = max_y;
    }
    // If the window is larger than the screen, shrink it.
    if to_i32(g.width) > screen.width() {
        g.width = screen.width() as u32;
    }
    if to_i32(g.height) > screen.height() {
        g.height = screen.height() as u32;
    }
    // Re-clamp position after possible resize.
    let max_x = screen.right().saturating_sub(to_i32(g.width));
    let max_y = screen.bottom().saturating_sub(to_i32(g.height));
    g.x = g.x.max(screen.left()).min(max_x);
    g.y = g.y.max(screen.top()).min(max_y);
    g
}

fn center_on_screen(geom: &WindowGeometry, screen: Rect) -> WindowGeometry {
    let cx = screen.left() + (screen.right() - screen.left()) / 2;
    let cy = screen.top() + (screen.bottom() - screen.top()) / 2;
    let mut g = geom.clone();
    g.x = cx - (to_i32(g.width) / 2);
    g.y = cy - (to_i32(g.height) / 2);
    // Clamp to screen (in case centering puts it off one edge — unlikely but safe).
    clamp_to_screen(&g, screen)
}
