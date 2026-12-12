//! The preferences a user keeps between runs: the scene to start, the
//! repository to type, the colour theme and its background, the sound and
//! its volume, the speed of each scene, and the place of the weather.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

use crate::scene::{ALL, Rate, SceneKind};
use crate::scenes::hourglass::Lengths;
use crate::scenes::typing::{Shortest, Speed};
use crate::scenes::weather::View;
use crate::sound::Volume;
use crate::theme;
use crate::weather::Location;

/// What shows where a scene is empty.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Background {
    /// The theme's own background colour.
    #[default]
    Theme,
    /// The terminal's background, so a transparent terminal shows through.
    Terminal,
}

#[derive(Debug, Clone, Default)]
pub struct Config {
    pub scene: Option<SceneKind>,
    pub repo: Option<String>,
    /// The place of the theme in `theme::THEMES`.
    pub theme: Option<usize>,
    pub background: Background,
    /// `None` where the file does not set it, which plays sound.
    pub sound: Option<bool>,
    pub volume: Volume,
    pub typing: Option<Speed>,
    pub hourglass: Lengths,
    pub shortest: Shortest,
    /// One for each scene in `ALL`, and `None` where the file sets none.
    pub rates: [Option<Rate>; ALL.len()],
    pub location: Option<Location>,
    pub view: View,
}

/// `None` with no home folder, because any user can put a file in the
/// shared temp folder, and a config read from there would let them choose
/// the repository and the target of a save.
pub fn default_path() -> Option<PathBuf> {
    xdg_dir("XDG_CONFIG_HOME", ".config").map(|folder| folder.join("config.toml"))
}

/// The `hearth` folder under the base folder that `variable` names, or
/// under `fallback` in the home folder. Relative paths would let the
/// launch directory select the configuration or cache.
pub fn xdg_dir(variable: &str, fallback: &str) -> Option<PathBuf> {
    let absolute = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|base| base.is_absolute())
    };
    absolute(variable)
        .or_else(|| absolute("HOME").map(|home| home.join(fallback)))
        .map(|base| base.join("hearth"))
}

impl Config {
    /// A missing file gives the defaults and is not created. Every other
    /// fault is an error that names the file and, where there is one, the
    /// key, so it can stop startup before the terminal opens.
    pub fn load(path: &Path) -> Result<Self, String> {
        let fail = |message: String| format!("{}: {message}", path.display());
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(fail(e.to_string())),
        };
        let document: DocumentMut = text.parse().map_err(|e| fail(format!("{e}")))?;
        let mut config = Self::default();
        for (key, item) in document.iter() {
            match key {
                "scene" => {
                    let kind = item.as_str().and_then(SceneKind::from_name);
                    config.scene =
                        Some(kind.ok_or_else(|| {
                            fail(format!("scene must be one of {}", scene_names()))
                        })?);
                }
                "repo" => {
                    let repo = item
                        .as_str()
                        .ok_or_else(|| fail("repo must be a string".into()))?;
                    config.repo = Some(repo.to_string());
                }
                "theme" => {
                    let place = item.as_str().and_then(theme::position);
                    config.theme = Some(place.ok_or_else(|| {
                        let names: Vec<&str> =
                            theme::THEMES.iter().map(|(name, _)| *name).collect();
                        fail(format!("theme must be one of {}", names.join(", ")))
                    })?);
                }
                "background" => {
                    config.background = match item.as_str() {
                        Some("theme") => Background::Theme,
                        Some("terminal") => Background::Terminal,
                        _ => return Err(fail("background must be theme or terminal".into())),
                    };
                }
                "sound" => {
                    let on = item.as_bool();
                    config.sound =
                        Some(on.ok_or_else(|| fail("sound must be true or false".into()))?);
                }
                "volume" => {
                    let volume = item
                        .as_integer()
                        .ok_or_else(Volume::range_message)
                        .and_then(Volume::from_percent);
                    config.volume = volume.map_err(|e| fail(format!("volume: {e}")))?;
                }
                "speed" => config.read_speeds(item).map_err(fail)?,
                "hourglass" => config.read_lengths(item).map_err(fail)?,
                "typing" => config.read_typing(item).map_err(fail)?,
                "weather" => config.read_weather(item).map_err(fail)?,
                other => {
                    return Err(fail(format!(
                        "{other} is not a setting. The settings are scene, repo, theme, background, sound, volume, speed, hourglass, typing and weather"
                    )));
                }
            }
        }
        Ok(config)
    }

    fn read_speeds(&mut self, item: &Item) -> Result<(), String> {
        let table = item
            .as_table_like()
            .ok_or_else(|| "speed must be a table of scene names".to_string())?;
        for (name, value) in table.iter() {
            if name == SceneKind::Typing.name() {
                let speed = value
                    .as_integer()
                    .ok_or_else(Speed::range_message)
                    .and_then(Speed::from_cps);
                self.typing = Some(speed.map_err(|e| format!("speed.{name}: {e}"))?);
                continue;
            }
            if name == SceneKind::Hourglass.name() {
                return Err(format!(
                    "speed.{name}: the hourglass keeps real time, so it has no speed. Its lengths are in [hourglass]"
                ));
            }
            let Some(kind) = SceneKind::from_name(name) else {
                return Err(format!(
                    "speed.{name} is not a scene. The scenes are {}",
                    scene_names()
                ));
            };
            let times = value
                .as_float()
                .or_else(|| value.as_integer().map(|whole| whole as f64));
            let rate = times
                .and_then(Rate::from_times)
                .ok_or_else(|| format!("speed.{name} must be one of {}", Rate::all_times()))?;
            self.rates[kind.slot()] = Some(rate);
        }
        Ok(())
    }

    fn read_lengths(&mut self, item: &Item) -> Result<(), String> {
        let table = item
            .as_table_like()
            .ok_or_else(|| "hourglass must be a table of work, break and long_break".to_string())?;
        for (name, value) in table.iter() {
            let length = value
                .as_integer()
                .ok_or_else(Lengths::range_message)
                .and_then(Lengths::minutes)
                .map_err(|e| format!("hourglass.{name} {e}"));
            match name {
                "work" => self.hourglass.work = length?,
                "break" => self.hourglass.r#break = length?,
                "long_break" => self.hourglass.long_break = length?,
                other => {
                    return Err(format!(
                        "hourglass.{other} is not a length. The lengths are work, break and long_break"
                    ));
                }
            }
        }
        Ok(())
    }

    fn read_typing(&mut self, item: &Item) -> Result<(), String> {
        let table = item
            .as_table_like()
            .ok_or_else(|| "typing must be a table that holds shortest".to_string())?;
        for (name, value) in table.iter() {
            if name != "shortest" {
                return Err(format!(
                    "typing.{name} is not a setting. Its one setting is shortest"
                ));
            }
            let share = value
                .as_float()
                .or_else(|| value.as_integer().map(|whole| whole as f64));
            let shortest = share
                .ok_or_else(Shortest::range_message)
                .and_then(Shortest::from_share);
            self.shortest = shortest.map_err(|e| format!("typing.{name} {e}"))?;
        }
        Ok(())
    }

    fn read_weather(&mut self, item: &Item) -> Result<(), String> {
        let table = item
            .as_table_like()
            .ok_or_else(|| "weather must be a table of latitude, longitude and view".to_string())?;
        let (mut latitude, mut longitude) = (None, None);
        for (name, value) in table.iter() {
            if name == "view" {
                self.view = value
                    .as_str()
                    .and_then(View::from_name)
                    .ok_or_else(|| format!("weather.view must be {}", View::NAMES))?;
                continue;
            }
            let degrees = value
                .as_float()
                .or_else(|| value.as_integer().map(|whole| whole as f64))
                .ok_or_else(|| format!("weather.{name} must be a number"));
            match name {
                "latitude" => latitude = Some(degrees?),
                "longitude" => longitude = Some(degrees?),
                other => {
                    return Err(format!(
                        "weather.{other} is not a setting. The settings are latitude, longitude and view"
                    ));
                }
            }
        }
        self.location = match (latitude, longitude) {
            (Some(latitude), Some(longitude)) => {
                Some(Location::new(latitude, longitude).map_err(|e| format!("weather.{e}"))?)
            }
            (None, None) => None,
            _ => return Err("weather needs both latitude and longitude".into()),
        };
        Ok(())
    }
}

/// Sets one speed in the file and keeps everything else in it, comments
/// and key order included. A missing file or folder is created.
pub fn save_speed(path: &Path, scene: SceneKind, speed: Value) -> io::Result<()> {
    update_document(path, |document| {
        let table = table(document, "speed")?;
        set_in_place(table, scene.name(), speed);
        Ok(())
    })
}

/// Sets the theme by its name in `theme::THEMES`, the same way.
pub fn save_theme(path: &Path, name: &str) -> io::Result<()> {
    update_document(path, |document| {
        set_in_place(document.as_table_mut(), "theme", Value::from(name));
        Ok(())
    })
}

/// Sets whether hearth plays sound, the same way.
pub fn save_sound(path: &Path, on: bool) -> io::Result<()> {
    update_document(path, |document| {
        set_in_place(document.as_table_mut(), "sound", Value::from(on));
        Ok(())
    })
}

/// Sets the volume, the same way.
pub fn save_volume(path: &Path, volume: Volume) -> io::Result<()> {
    update_document(path, |document| {
        set_in_place(
            document.as_table_mut(),
            "volume",
            Value::from(i64::from(volume.percent())),
        );
        Ok(())
    })
}

/// Sets the view of the weather scene, the same way.
pub fn save_view(path: &Path, view: View) -> io::Result<()> {
    update_document(path, |document| {
        let table = table(document, "weather")?;
        set_in_place(table, "view", Value::from(view.name()));
        Ok(())
    })
}

/// Sets the place of the weather, the same way.
pub fn save_location(path: &Path, location: Location) -> io::Result<()> {
    update_document(path, |document| {
        let table = table(document, "weather")?;
        set_in_place(table, "latitude", Value::from(location.latitude()));
        set_in_place(table, "longitude", Value::from(location.longitude()));
        Ok(())
    })
}

/// Sets the three hourglass lengths in whole minutes, the same way.
pub fn save_lengths(path: &Path, lengths: Lengths) -> io::Result<()> {
    update_document(path, |document| {
        let table = table(document, "hourglass")?;
        for (key, length) in [
            ("work", lengths.work),
            ("break", lengths.r#break),
            ("long_break", lengths.long_break),
        ] {
            let minutes = i64::try_from(length.as_secs() / 60).unwrap_or(i64::MAX);
            set_in_place(table, key, Value::from(minutes));
        }
        Ok(())
    })
}

fn table<'a>(document: &'a mut DocumentMut, name: &str) -> io::Result<&'a mut dyn TableLike> {
    document
        .entry(name)
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("{name} is not a table")))
}

fn read_document(path: &Path) -> io::Result<DocumentMut> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    text.parse()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Replaced in place, because a new key would drop the comment above it
/// and the one after the old value.
fn set_in_place(table: &mut dyn TableLike, key: &str, mut value: Value) {
    match table.get_mut(key) {
        Some(item) => {
            if let Some(old) = item.as_value() {
                *value.decor_mut() = old.decor().clone();
            }
            *item = Item::Value(value);
        }
        None => {
            table.insert(key, Item::Value(value));
        }
    }
}

/// Some Linux systems, NixOS among them, have no `/bin/cp`.
#[cfg(target_os = "macos")]
const CP: &str = "/bin/cp";
#[cfg(not(target_os = "macos"))]
const CP: &str = "cp";

/// The directory lock survives replacement of the config file and covers
/// saves through symlinks to the same target.
fn update_document(
    path: &Path,
    edit: impl FnOnce(&mut DocumentMut) -> io::Result<()>,
) -> io::Result<()> {
    let path = match fs::canonicalize(path) {
        Ok(target) => target,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_symlink()) {
                return Err(error);
            }
            path.to_path_buf()
        }
        Err(error) => return Err(error),
    };
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(folder)?;
    let directory = fs::File::open(folder)?;
    directory.lock()?;
    let mut document = read_document(&path)?;
    edit(&mut document)?;
    let stage = tempfile::Builder::new()
        .prefix(".hearth-save-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(folder)
        .map_err(|error| io::Error::from(error.kind()))?;
    // macOS can grant access through inherited ACLs even on a 0700 directory.
    #[cfg(target_os = "macos")]
    if !Command::new("/bin/chmod")
        .arg("-N")
        .arg(stage.path())
        .output()?
        .status
        .success()
    {
        return Err(io::Error::other(
            "cannot make the staging directory private",
        ));
    }
    let temp = stage.path().join("config.toml");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let original = match fs::metadata(&path) {
        Ok(metadata) => {
            // Native cp preserves access control lists as well as Unix mode bits.
            let copied = Command::new(CP).arg("-p").arg(&path).arg(&temp).output()?;
            if !copied.status.success() {
                return Err(io::Error::other(
                    "cannot preserve config access permissions",
                ));
            }
            Some(metadata)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    // The descriptor stays writable even when the copied mode is read-only.
    file.set_len(0)?;
    file.write_all(document.to_string().as_bytes())?;
    if let Some(original) = original {
        let copied = fs::metadata(&temp)?;
        let access = |metadata: &fs::Metadata| (metadata.uid(), metadata.gid(), metadata.mode());
        if copied.ino() != file.metadata()?.ino() || access(&original) != access(&copied) {
            return Err(io::Error::other(
                "cannot preserve config ownership and mode",
            ));
        }
    }
    file.sync_all()?;
    fs::rename(temp, path)
}

fn scene_names() -> String {
    ALL.iter()
        .map(|kind| kind.name())
        .collect::<Vec<_>>()
        .join(", ")
}
