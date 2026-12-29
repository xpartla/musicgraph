//! Finds, downloads and loads the ONNX Runtime library.
//!
//! The library is loaded while the program runs, because the prebuilt static
//! one does not link on Ubuntu 22.04. It is looked for in this order:
//!
//! 1. `libonnxruntime.so` next to the program, where the release archive has it;
//! 2. the file named by the environment variable `ORT_DYLIB_PATH`, for example
//!    a build with GPU support;
//! 3. the cache folder, into which the official release is downloaded.
//!
//! The version is the last official one without telemetry. From 1.29 on, the
//! official Linux builds send usage events to Microsoft, and switching that off
//! completely takes an environment variable set before the program starts.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use mg_core::SeparateError;
use ort::environment::Environment;

use crate::download::{DownloadProgress, RemoteFile, ensure, sha256};

const VERSION: &str = "1.28.1";
const LIBRARY: &str = "libonnxruntime.so";
const LIBRARY_SHA256: &str = "e38d2cec3d582c41786bdd428865fc017145599666cb7c82410e52496e7e066d";
const ARCHIVE: RemoteFile = RemoteFile {
    name: "ONNX Runtime",
    url: "https://github.com/microsoft/onnxruntime/releases/download/v1.28.1/onnxruntime-linux-x64-1.28.1.tgz",
    size: 9_127_154,
    sha256: "2529aef968d0ad0603365054bc46ebefa7f0fe3bc12f28c5f729c99ddffe2a81",
};

/// What is taken out of the archive, and the name it gets. The licence asks for
/// its text to go wherever the library goes.
const CONTENTS: [(&str, &str); 3] = [
    ("LICENSE", "onnxruntime-LICENSE.txt"),
    ("ThirdPartyNotices.txt", "onnxruntime-ThirdPartyNotices.txt"),
    // Last, so that the library is there only when everything is.
    ("lib/libonnxruntime.so.1.28.1", LIBRARY),
];

/// Puts the library and its licence texts into `folder`, downloading them if
/// they are not there yet. Returns the path of the library.
pub fn install(
    folder: &Path,
    progress: &mut dyn FnMut(DownloadProgress),
) -> Result<PathBuf, SeparateError> {
    let library = folder.join(LIBRARY);
    let is_installed = File::open(&library)
        .and_then(|mut file| sha256(&mut file))
        .is_ok_and(|hash| hash == LIBRARY_SHA256);
    if is_installed {
        return Ok(library);
    }
    let archive = folder.join("onnxruntime.tgz");
    ensure(&ARCHIVE, &archive, progress)?;
    unpack(&archive, folder).map_err(|e| {
        SeparateError::Model(format!(
            "cannot unpack ONNX Runtime into {}: {e}",
            folder.display()
        ))
    })?;
    // The archive is of no further use. Leaving it there does no harm.
    let _ = std::fs::remove_file(&archive);
    Ok(library)
}

/// Extracts [`CONTENTS`]. Each file appears under its name only once complete.
fn unpack(archive: &Path, folder: &Path) -> io::Result<()> {
    for (wanted, name) in CONTENTS {
        // The entries come in any order, so the archive is read once per file.
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(File::open(archive)?));
        let mut found = false;
        for entry in archive.entries()? {
            let mut entry = entry?;
            // Everything is inside one folder named after the version.
            let path: PathBuf = entry.path()?.components().skip(1).collect();
            if path != Path::new(wanted) {
                continue;
            }
            let temporary = folder.join(format!("{name}.{}.part", std::process::id()));
            io::copy(&mut entry, &mut File::create(&temporary)?)?;
            std::fs::rename(&temporary, folder.join(name))?;
            found = true;
            break;
        }
        if !found {
            return Err(io::Error::other(format!("{wanted} is not in the archive")));
        }
    }
    Ok(())
}

/// The library to load, if there is one that does not need a download.
fn provided(program: Option<&Path>, variable: Option<PathBuf>) -> Option<PathBuf> {
    let beside = program
        .and_then(Path::parent)
        .map(|folder| folder.join(LIBRARY));
    beside
        .filter(|path| path.is_file())
        .or(variable.filter(|path| !path.as_os_str().is_empty()))
}

/// Makes sure a library is available and returns its path.
pub(crate) fn locate(
    cache_dir: &Path,
    progress: &mut dyn FnMut(DownloadProgress),
) -> Result<PathBuf, SeparateError> {
    let program = std::env::current_exe().ok();
    let variable = std::env::var_os("ORT_DYLIB_PATH").map(PathBuf::from);
    match provided(program.as_deref(), variable) {
        Some(path) => Ok(path),
        None => install(
            &cache_dir.join(format!("runtime/onnxruntime-{VERSION}")),
            progress,
        ),
    }
}

/// Loads the library, once per process. Later calls return the same one,
/// whatever their path.
///
/// The caller must not run this on two threads at the same time.
pub(crate) fn load(library: &Path) -> Result<&'static Environment, SeparateError> {
    static ENVIRONMENT: OnceLock<Environment> = OnceLock::new();
    if let Some(environment) = ENVIRONMENT.get() {
        return Ok(environment);
    }
    let failed = |e: &dyn std::fmt::Display| {
        SeparateError::Model(format!(
            "cannot load ONNX Runtime from {}: {e}",
            library.display()
        ))
    };
    let environment = ort::init_from(library)
        .map_err(|e| failed(&e))?
        .with_name("musicgraph")
        // The downloaded library has none; one named by the user may.
        .with_telemetry(false)
        .build()
        .map_err(|e| failed(&e))?;
    Ok(ENVIRONMENT.get_or_init(|| environment))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_library_beside_the_program_comes_first() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("musicgraph");
        let variable = Some(PathBuf::from("/opt/gpu/libonnxruntime.so"));
        assert_eq!(provided(Some(&program), variable.clone()), variable);
        assert_eq!(provided(Some(&program), Some(PathBuf::new())), None);
        assert_eq!(provided(None, None), None);
        let beside = folder.path().join(LIBRARY);
        std::fs::write(&beside, b"").unwrap();
        assert_eq!(provided(Some(&program), variable), Some(beside));
    }

    fn archive(path: &Path, files: &[(&str, &[u8])]) {
        let encoder =
            flate2::write::GzEncoder::new(File::create(path).unwrap(), flate2::Compression::fast());
        let mut builder = tar::Builder::new(encoder);
        for (name, content) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            builder.append_data(&mut header, name, *content).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap();
    }

    #[test]
    fn unpacks_only_the_library_and_the_licences() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.tgz");
        let library = "ort/lib/libonnxruntime.so.1.28.1";
        archive(
            &path,
            &[
                (library, b"code"),
                ("ort/include/api.h", b"no"),
                ("ort/LICENSE", b"terms"),
                ("ort/ThirdPartyNotices.txt", b"notices"),
            ],
        );
        let target = folder.path().join("target");
        std::fs::create_dir(&target).unwrap();
        unpack(&path, &target).unwrap();
        let read = |name: &str| std::fs::read(target.join(name)).unwrap();
        assert_eq!(read(LIBRARY), b"code");
        assert_eq!(read("onnxruntime-LICENSE.txt"), b"terms");
        assert_eq!(read("onnxruntime-ThirdPartyNotices.txt"), b"notices");
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 3);

        archive(&path, &[(library, b"code")]);
        let error = unpack(&path, &target).unwrap_err();
        assert!(error.to_string().contains("LICENSE"), "{error}");
    }

    #[test]
    fn something_that_is_not_the_library_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(LIBRARY);
        std::fs::write(&path, b"not a library").unwrap();
        for path in [path, folder.path().join("missing.so")] {
            let error = load(&path).unwrap_err().to_string();
            assert!(error.contains(&*path.to_string_lossy()), "{error}");
        }
    }
}
