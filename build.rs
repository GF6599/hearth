use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

#[path = "src/source_file.rs"]
mod source_file;

/// Lists every `.rs` file under `src` and `tests` into a table of
/// source text, so the typing scene can type the crate's own
/// source without a checkout at run time.
fn main() -> io::Result<()> {
    let (Ok(root), Ok(out)) = (env::var("CARGO_MANIFEST_DIR"), env::var("OUT_DIR")) else {
        eprintln!("build.rs: cargo did not set CARGO_MANIFEST_DIR and OUT_DIR");
        std::process::exit(1);
    };
    let root = PathBuf::from(root);
    let directory = fs::File::open(&root)?;
    let mut paths = Vec::new();
    for dir in ["src", "tests"] {
        println!("cargo:rerun-if-changed={dir}");
        collect(&root.join(dir), &root, &mut paths);
    }
    paths.sort();

    let mut code = String::from("static EMBEDDED: &[(&str, &str)] = &[\n");
    for relative in &paths {
        let mut file = source_file::open(&directory, Path::new(relative)).map_err(|error| {
            io::Error::new(error.kind(), format!("cannot open {relative}: {error}"))
        })?;
        let mut source = String::new();
        file.read_to_string(&mut source).map_err(|error| {
            io::Error::new(error.kind(), format!("cannot read {relative}: {error}"))
        })?;
        code.push_str(&format!("    ({relative:?}, {source:?}),\n"));
    }
    code.push_str("];\n");
    fs::write(PathBuf::from(out).join("embedded.rs"), code)
}

fn collect(dir: &Path, root: &Path, out: &mut Vec<String>) {
    if !fs::symlink_metadata(dir).is_ok_and(|entry| entry.is_dir()) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect(&path, root, out);
        } else if kind.is_file()
            && path.extension().is_some_and(|ext| ext == "rs")
            && let Ok(relative) = path.strip_prefix(root)
        {
            let relative: Vec<String> = relative
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            out.push(relative.join("/"));
        }
    }
}
