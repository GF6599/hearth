use std::fs::File;
use std::io;
use std::path::{Component, Path};

use rustix::fs::{Mode, OFlags, openat};

/// Holds each parent directory open while resolving the next component.
/// A link substituted for any component is never followed.
pub fn open(root: &File, path: &Path) -> io::Result<File> {
    let mut directory = root.try_clone()?;
    let mut components = path.components().peekable();
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW;
        if components.peek().is_none() {
            return Ok(openat(&directory, name, flags | OFlags::NONBLOCK, Mode::empty())?.into());
        }
        directory = openat(&directory, name, flags | OFlags::DIRECTORY, Mode::empty())?.into();
    }
    Err(io::ErrorKind::InvalidInput.into())
}
