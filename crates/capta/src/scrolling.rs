//! Live capture runs after selection and its input hooks have been dropped.
mod automatic;
mod panel;

use crate::{messages::TIMER_SCROLL, overlay::ScrollFrame, screen};
use automatic::{Driver, Motion};
use capta_core::capture::{CAPTURE_LIMIT, IDLE_LIMIT};
use capta_core::geom::Rect;
use capta_core::image::Image;
use capta_core::scroll::{self, Mode, Progress, Stitch};
use capta_editor::language::tr;
use panel::Panel;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
use windows::core::{Error, Result};

pub struct Scroll {
    pub area: Rect,
    pub preview: Duration,
    _timer: PanelTimer,
    _frame: ScrollFrame,
    panel: Panel,
    stitch: Stitch,
    driver: Option<Driver>,
    started: Instant,
    active: Instant,
    status: Status,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Manual,
    Auto,
    Lost,
    Limit,
    Unsupported,
    Ready,
}

impl Scroll {
    pub fn start(owner: HWND, area: Rect, mode: Mode, preview: Duration) -> Result<Self> {
        if !scroll::fits(area.width(), area.height()) || area.width() < 24 || area.height() < 24 {
            return Err(Error::new(
                windows::Win32::Foundation::E_INVALIDARG,
                tr(
                    "Select a region at least 24 px on each side and at most 32 MP.",
                    "한 변이 24픽셀 이상이고 3,200만 픽셀 이하인 영역을 선택하세요.",
                ),
            ));
        }
        screen::wait_for_frames();
        let stitch = Stitch::new(screen::copy(area)?, mode).expect("checked area");
        let frame = ScrollFrame::show(area)?;
        let mut panel = Panel::new(area)?;
        let driver = (mode != Mode::Manual).then(|| Driver::start(area)).flatten();
        let status = if driver.is_some() {
            Status::Auto
        } else if mode == Mode::Manual {
            Status::Manual
        } else {
            Status::Unsupported
        };
        panel.draw(stitch.image(), status)?;
        let now = Instant::now();
        let this = Self {
            area,
            preview,
            _timer: PanelTimer(owner),
            _frame: frame,
            panel,
            stitch,
            driver,
            started: now,
            active: now,
            status,
        };
        // SAFETY: our control window. Drop stops the timer on every exit.
        if unsafe { SetTimer(Some(owner), TIMER_SCROLL, 80, None) } == 0 {
            return Err(Error::from_thread());
        }
        Ok(this)
    }

    pub fn action(&self, w: WPARAM, l: LPARAM) -> Option<bool> {
        self.panel.action(w, l)
    }

    pub fn expired(&self) -> bool {
        self.started.elapsed() >= CAPTURE_LIMIT || self.active.elapsed() >= IDLE_LIMIT
    }

    pub fn tick(&mut self) -> Result<bool> {
        let before = self.status;
        if let Some(driver) = &mut self.driver {
            match driver.poll(self.stitch.direction()) {
                Motion::Waiting => return Ok(false),
                Motion::Edge => {
                    if self.stitch.turn() {
                        return Ok(false);
                    }
                    self.driver = None;
                    self.status = Status::Ready;
                    self.panel.draw(self.stitch.image(), self.status)?;
                    return Ok(true);
                }
                Motion::Unavailable => {
                    self.driver = None;
                    self.status = Status::Unsupported;
                }
                Motion::Sample => {}
            }
        }
        if matches!(self.status, Status::Limit | Status::Ready) {
            return Ok(false);
        }
        let progress = self.stitch.push(screen::copy(self.area)?);
        match progress {
            Progress::Joined => {
                self.active = Instant::now();
                if let Some(driver) = &mut self.driver {
                    driver.accept();
                } else {
                    self.status = Status::Manual;
                }
            }
            Progress::Same | Progress::Lost => {
                if let Some(driver) = &self.driver {
                    if !driver.stalled() {
                        return Ok(false);
                    }
                    self.driver = None;
                    self.status = Status::Unsupported;
                }
                if progress == Progress::Lost {
                    self.status = Status::Lost;
                } else if self.status == Status::Lost {
                    self.status = Status::Manual;
                }
            }
            Progress::Limit => {
                self.driver = None;
                self.status = Status::Limit;
            }
        }
        if before != self.status || progress == Progress::Joined {
            self.panel.draw(self.stitch.image(), self.status)?;
        }
        Ok(false)
    }

    pub fn finish(mut self) -> Result<Image> {
        // Include a manual scroll made just before Enter, between timer ticks.
        if self.driver.is_none() && !matches!(self.status, Status::Ready | Status::Limit) {
            self.stitch.push(screen::copy(self.area)?);
        }
        Ok(self.stitch.finish())
    }
}

impl Drop for PanelTimer {
    fn drop(&mut self) {
        // SAFETY: the timer belongs to our control window.
        unsafe {
            let _ = KillTimer(Some(self.0), TIMER_SCROLL);
        }
    }
}
struct PanelTimer(HWND);
