use std::io;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Parser;

use crate::app::App;
use crate::config::Config;
use crate::corpus::Corpus;
use crate::scene::SceneKind;
use crate::scenes::typing;
use crate::weather::{self, LATITUDE, LONGITUDE, Location};

#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Cli {
    /// The scene to run. With none, the picker opens
    #[arg(value_enum)]
    pub scene: Option<SceneKind>,

    /// Seed for the random source, so a run can be replayed
    #[arg(long)]
    pub seed: Option<u64>,

    /// What the typing scene types: a checkout, `owner/name` on GitHub, or a
    /// clone address. Without it, hearth types its own source
    #[arg(long, value_name = "REPO")]
    pub repo: Option<String>,

    /// Where the weather scene looks, in degrees north. It comes before
    /// the `[weather]` table of the config file
    #[arg(long, value_name = "DEGREES", requires = "longitude", allow_negative_numbers = true, value_parser = latitude)]
    pub latitude: Option<f64>,

    /// Where the weather scene looks, in degrees east
    #[arg(long, value_name = "DEGREES", requires = "latitude", allow_negative_numbers = true, value_parser = longitude)]
    pub longitude: Option<f64>,
}

fn latitude(text: &str) -> Result<f64, String> {
    number(text).and_then(|value| weather::degrees(value, LATITUDE))
}

fn longitude(text: &str) -> Result<f64, String> {
    number(text).and_then(|value| weather::degrees(value, LONGITUDE))
}

fn number(text: &str) -> Result<f64, String> {
    text.parse().map_err(|_| "must be a number".to_string())
}

impl Cli {
    /// The seed given on the command line, or one from the clock, so two
    /// runs started in the same second still differ by their nanoseconds.
    pub fn seed(&self) -> u64 {
        self.seed.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos() as u64)
                .unwrap_or_default()
        })
    }

    pub fn repo<'a>(&'a self, config: &'a Config) -> Option<&'a str> {
        self.repo.as_deref().or(config.repo.as_deref())
    }

    pub fn location(&self, config: &Config) -> Option<Location> {
        match (self.latitude, self.longitude) {
            (Some(latitude), Some(longitude)) => Location::new(latitude, longitude).ok(),
            _ => config.location,
        }
    }

    pub fn app(&self, config: &Config, corpus: Arc<Corpus>) -> App {
        let config = Config {
            location: self.location(config),
            ..config.clone()
        };
        App::configured(self.scene.or(config.scene), self.seed(), corpus, &config)
    }

    pub fn start(&self, config: &Config) -> io::Result<App> {
        let scene = self.scene.or(config.scene);
        if let Some(repo) = self.repo(config)
            && !scene.is_some_and(SceneKind::uses_repository)
        {
            return Ok(self
                .app(config, Arc::default())
                .defer_repository(repo.to_owned()));
        }
        let corpus = self.corpus(config)?;
        if scene == Some(SceneKind::Typing) && self.repo(config).is_some() {
            if corpus.is_empty() {
                return Err(io::Error::other("that repository has no text file to type"));
            }
            if !typing::has_snippet(&corpus) {
                return Err(io::Error::other("that repository has no function to type"));
            }
        }
        Ok(self.app(config, Arc::new(corpus)))
    }

    pub fn corpus(&self, config: &Config) -> io::Result<Corpus> {
        let Some(repo) = self.repo(config) else {
            let corpus = Corpus::embedded();
            return Ok(match std::env::current_dir() {
                Ok(here) => corpus.with_history_root(here),
                Err(_) => corpus,
            });
        };
        crate::corpus::read_repository(repo)
    }
}
