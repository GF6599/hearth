use std::time::Instant;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};

use crate::scene::{self, Rng, Scene};
use crate::sound::Cue;
use crate::theme::Palette;
use crate::weather::{Report, Source, Watch};

mod sky;

use sky::Sky;

pub const READING: &str = "reading the weather";
pub const NO_LOCATION: &str = "press e to give the place of the weather";
/// The licence of Open-Meteo's data, CC BY 4.0, asks for this credit next
/// to every place the data shows.
pub const CREDIT: &str = "weather data by Open-Meteo.com";
const NO_THREAD: &str = "cannot start a thread to read the weather";

/// How the scene draws the weather: as a landscape with the weather in it,
/// or as one large icon with the temperature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    Sky,
    Emblem,
}

impl View {
    pub const NAMES: &str = "sky or emblem";

    pub fn name(self) -> &'static str {
        match self {
            View::Sky => "sky",
            View::Emblem => "emblem",
        }
    }

    pub fn from_name(name: &str) -> Option<View> {
        [View::Sky, View::Emblem]
            .into_iter()
            .find(|view| view.name() == name)
    }

    pub fn other(self) -> View {
        match self {
            View::Sky => View::Emblem,
            View::Emblem => View::Sky,
        }
    }
}

#[derive(Debug)]
pub struct Weather {
    palette: &'static Palette,
    source: Option<Source>,
    /// The reads on their way from a thread that fetches, so the app never
    /// waits on the network.
    reading: Option<Watch>,
    /// The last good read and when it landed. A failed read after it keeps
    /// it on screen, so a short loss of the network does not blank the sky.
    report: Option<(Report, Instant)>,
    /// Why the reads since the last good one failed.
    failure: Option<String>,
    view: View,
    sky: Sky,
    cues: Vec<Cue>,
}

impl Weather {
    /// Starts watching the forecast on the scene's first visible tick.
    pub fn new(rng: Rng, palette: &'static Palette, source: Option<Source>) -> Self {
        Self {
            palette,
            source,
            reading: None,
            report: None,
            failure: None,
            view: View::default(),
            sky: Sky::new(rng, palette),
            cues: Vec::new(),
        }
    }

    /// The scene with the clock of its sky `ticks` on and nothing else
    /// moved, for a test of a run too long to tick through.
    pub fn after(mut self, ticks: u64) -> Self {
        self.sky.set_clock(ticks);
        self
    }

    fn shows_sky(&self) -> bool {
        self.report.is_some()
    }

    fn line(&self, text: &str, row: u16, colour: Color, area: Rect, buf: &mut Buffer) {
        let length = text.chars().count() as u16;
        let x = area.x + area.width.saturating_sub(length) / 2;
        buf.set_stringn(
            x,
            row,
            text,
            usize::from(area.width - (x - area.x)),
            Style::default().fg(colour),
        );
    }
}

impl Scene for Weather {
    fn hide(&mut self) {
        self.reading = None;
        self.failure = None;
    }

    fn tick(&mut self, area: Rect) {
        if area.is_empty() {
            self.hide();
            return;
        }
        if self.reading.is_none()
            && self.failure.is_none()
            && let Some(source) = &self.source
        {
            self.reading = source
                .clone()
                .watch(self.report.as_ref().map(|(_, at)| *at));
            if self.reading.is_none() {
                self.failure = Some(NO_THREAD.to_string());
            }
        }
        match self.reading.as_ref().and_then(Watch::latest) {
            Some(Ok(report)) => {
                self.report = Some((report, Instant::now()));
                self.failure = None;
            }
            Some(Err(reason)) => self.failure = Some(reason),
            None => {}
        }
        if let Some((report, _)) = &self.report {
            self.sky.tick(report.weather());
            self.sky
                .cues(report.weather(), report.day(), &mut self.cues);
        }
    }

    fn drain_cues(&mut self, out: &mut Vec<Cue>) {
        out.append(&mut self.cues);
    }

    fn set_progress(&mut self, progress: f64) -> bool {
        self.shows_sky() && self.sky.set_progress(progress)
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let Some(location) = self.source.as_ref().map(Source::location) else {
            scene::draw_notice(NO_LOCATION, area, self.palette, buf);
            return;
        };
        let Some((report, landed)) = &self.report else {
            let notice = self.failure.as_deref().unwrap_or(READING);
            scene::draw_notice(notice, area, self.palette, buf);
            return;
        };
        match self.view {
            View::Sky => self
                .sky
                .render(report.weather(), report.day(), self.palette, area, buf),
            View::Emblem => self.sky.emblem(
                report.weather(),
                report.day(),
                report.temperature(),
                self.palette,
                area,
                buf,
            ),
        }
        let top = area.y + u16::from(area.height > 2);
        let bottom = area.y + area.height - 1;
        let mut status = report.status(location);
        if let Some(reason) = &self.failure {
            let minutes = landed.elapsed().as_secs() / 60;
            status = format!("{status} · {minutes} min ago");
            if top + 1 < bottom {
                self.line(reason, top + 1, self.sky.status(), area, buf);
            }
        }
        self.line(&status, top, self.sky.status(), area, buf);
        self.line(CREDIT, bottom, self.palette.subtle, area, buf);
    }

    fn set_view(&mut self, view: View) {
        self.view = view;
    }

    fn repaint(&mut self, palette: &'static Palette) -> bool {
        self.palette = palette;
        self.sky.repaint(palette);
        true
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::{
        theme,
        weather::{Location, parse},
    };
    use rand::SeedableRng;

    /// A short pane shows the report and credit.
    /// Given: two rows and a clear weather report.
    /// When: the scene renders.
    /// Then: the conditions and credit occupy separate rows.
    /// Why it matters: the credit can hide the temperature.
    #[test]
    fn two_rows_show_weather_and_credit() {
        // Given:
        let area = Rect::new(0, 0, 80, 2);
        let location = Location::new(1.0, 2.0).unwrap();
        let mut scene = Weather::new(
            Rng::seed_from_u64(7),
            &theme::ROSE_PINE,
            Some(Source::new(crate::weather::OPEN_METEO, location)),
        );
        let report = parse(
            r#"{"current":{"weather_code":0,"temperature_2m":7,"wind_speed_10m":2,"is_day":1}}"#,
        )
        .unwrap();
        scene.report = Some((report, Instant::now()));

        // When:
        let mut shown = Buffer::empty(area);
        scene.render(area, &mut shown);

        // Then:
        let row = |y| {
            (0..area.width)
                .map(|x| shown[(x, y)].symbol())
                .collect::<String>()
        };
        assert!(row(0).contains("clear sky · 7 °C"));
        assert!(row(1).contains(CREDIT));
    }
}
