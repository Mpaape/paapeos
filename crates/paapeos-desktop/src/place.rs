//! The window's place, remembered between runs: its size, its position,
//! and whether it was maximised or full screen, kept in `desktop.toml`.
//!
//! A position is restored only while enough of the window would still be
//! on one of the screens: a screen that was unplugged leaves the window to
//! the system to place.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// The smallest window the shell is drawn in, in logical pixels.
pub const MIN_WIDTH: u32 = 480;
/// The smallest window height, in logical pixels.
pub const MIN_HEIGHT: u32 = 360;
/// How much of the window, in each direction, must stay on a screen for
/// its position to be kept.
const VISIBLE: i64 = 64;

/// The window as it was left, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
    /// Maximised.
    #[serde(default)]
    pub maximized: bool,
    /// Full screen.
    #[serde(default)]
    pub fullscreen: bool,
}

/// One screen, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
}

/// Where and how big to open the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fitted {
    /// The position, or `None` to let the system place it.
    pub position: Option<(i32, i32)>,
    /// The size.
    pub size: (u32, u32),
    /// Maximised.
    pub maximized: bool,
    /// Full screen.
    pub fullscreen: bool,
}

#[derive(Serialize, Deserialize)]
struct File {
    window: Placement,
}

impl Placement {
    /// The placement kept in `path`; `None` when there is none or the file
    /// cannot be read, which is never an error: the window opens where the
    /// system puts it.
    #[must_use]
    pub fn load(path: &Path) -> Option<Placement> {
        let text = std::fs::read_to_string(path).ok()?;
        toml::from_str::<File>(&text).ok().map(|file| file.window)
    }

    /// Writes this placement to `path`.
    ///
    /// # Errors
    ///
    /// The I/O error when the directory or the file cannot be written.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string(&File { window: *self })
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let temporary = path.with_extension("toml.new");
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, path)
    }

    /// Where and how big to open the window on these screens.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_desktop::place::{Area, Placement};
    ///
    /// let screen = Area { x: 0, y: 0, width: 1920, height: 1080 };
    /// let kept = Placement { x: 3000, y: 100, width: 1280, height: 800, maximized: false, fullscreen: false };
    /// // The screen it was on is gone: the system places it.
    /// assert_eq!(kept.fit(&[screen]).position, None);
    /// ```
    #[must_use]
    pub fn fit(&self, screens: &[Area]) -> Fitted {
        let largest = screens.iter().map(|area| (area.width, area.height)).fold(
            None,
            |most: Option<(u32, u32)>, size| {
                Some(most.map_or(size, |most| (most.0.max(size.0), most.1.max(size.1))))
            },
        );
        let (mut width, mut height) = (self.width.max(MIN_WIDTH), self.height.max(MIN_HEIGHT));
        if let Some((most_width, most_height)) = largest {
            width = width.min(most_width.max(MIN_WIDTH));
            height = height.min(most_height.max(MIN_HEIGHT));
        }
        let visible = screens.iter().any(|area| {
            let overlap_x = (i64::from(self.x) + i64::from(width))
                .min(i64::from(area.x) + i64::from(area.width))
                - i64::from(self.x).max(i64::from(area.x));
            let overlap_y = (i64::from(self.y) + i64::from(height))
                .min(i64::from(area.y) + i64::from(area.height))
                - i64::from(self.y).max(i64::from(area.y));
            overlap_x >= VISIBLE && overlap_y >= VISIBLE
        });
        Fitted {
            position: visible.then_some((self.x, self.y)),
            size: (width, height),
            maximized: self.maximized,
            fullscreen: self.fullscreen,
        }
    }
}

#[cfg(test)]
mod tests;
