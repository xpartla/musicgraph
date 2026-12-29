//! Fetches large files, resuming where an earlier attempt stopped.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use mg_core::SeparateError;
use sha2::{Digest, Sha256};

/// How far the download of one file has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    /// What is being downloaded, for people to read.
    pub name: &'static str,
    /// Bytes present so far, including those of an earlier attempt.
    pub done: u64,
    /// Size of the whole file in bytes.
    pub total: u64,
}

/// A file with known contents somewhere on the network.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RemoteFile {
    pub(crate) name: &'static str,
    pub(crate) url: &'static str,
    pub(crate) size: u64,
    /// Lower-case hexadecimal.
    pub(crate) sha256: &'static str,
}

const ATTEMPTS: u32 = 3;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const STALL_TIMEOUT: Duration = Duration::from_secs(60);

/// Makes sure that `path` holds `file`, downloading it when it is missing or
/// damaged.
///
/// The download goes to `<path>.part` first, so `path` never holds half a file.
/// A second process that wants the same file waits for the first.
pub(crate) fn ensure(
    file: &RemoteFile,
    path: &Path,
    progress: &mut dyn FnMut(DownloadProgress),
) -> Result<(), SeparateError> {
    if holds(path, file.sha256) {
        return Ok(());
    }
    let failed = |reason: &dyn std::fmt::Display| {
        let state = if path.exists() {
            "damaged"
        } else {
            "not found"
        };
        SeparateError::Model(format!(
            "{} {state} at {}, and downloading it from {} failed: {reason}. \
             Check the network and try again, or save the file at that path yourself",
            file.name,
            path.display(),
            file.url,
        ))
    };

    let mut partial = open_partial(path).map_err(|e| failed(&e))?;
    partial.lock().map_err(|e| failed(&e))?;
    // Another process may have finished the job while this one waited.
    if holds(path, file.sha256) {
        return Ok(());
    }

    let mut attempt = 1;
    loop {
        let result = fetch(file, &mut partial, progress).and_then(|()| {
            partial.seek(SeekFrom::Start(0))?;
            if sha256(&mut partial)? == file.sha256 {
                return Ok(());
            }
            partial.set_len(0)?; // Nothing in it can be trusted.
            Err(Failure::Again("the checksum does not match".to_owned()))
        });
        match result {
            Ok(()) => break,
            Err(Failure::Again(_)) if attempt < ATTEMPTS => {
                std::thread::sleep(Duration::from_millis(500) * attempt);
                attempt += 1;
            }
            Err(Failure::Again(reason) | Failure::Final(reason)) => return Err(failed(&reason)),
        }
    }
    partial
        .sync_all()
        .and_then(|()| std::fs::rename(partial_path(path), path))
        .map_err(|e| failed(&e))
}

/// Whether `path` is a file with this SHA-256.
fn holds(path: &Path, expected: &str) -> bool {
    File::open(path)
        .and_then(|mut file| sha256(&mut file))
        .is_ok_and(|actual| actual == expected)
}

/// The SHA-256 of everything left to read, in lower-case hexadecimal.
pub(crate) fn sha256(reader: &mut dyn Read) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut block = vec![0; 1 << 20];
    loop {
        match reader.read(&mut block) {
            Ok(0) => break,
            Ok(count) => hasher.update(&block[..count]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn partial_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".part");
    name.into()
}

fn open_partial(path: &Path) -> io::Result<File> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(partial_path(path))
}

enum Failure {
    /// Trying again may help.
    Again(String),
    /// It will not.
    Final(String),
}

/// Trouble with the local file.
impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Final(error.to_string())
    }
}

/// Completes `partial`, continuing after the bytes it already has.
fn fetch(
    file: &RemoteFile,
    partial: &mut File,
    progress: &mut dyn FnMut(DownloadProgress),
) -> Result<(), Failure> {
    let mut done = partial.metadata()?.len();
    if done > file.size {
        partial.set_len(0)?;
        done = 0;
    }
    if done == file.size {
        return Ok(());
    }

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_per_read(Some(STALL_TIMEOUT))
        .build()
        .into();
    let mut request = agent.get(file.url).header("Accept-Encoding", "identity");
    if done > 0 {
        request = request.header("Range", format!("bytes={done}-"));
    }
    let response = request.call().map_err(|error| match error {
        // The server answered, and will say the same next time.
        ureq::Error::StatusCode(code @ 400..=499) => Failure::Final(format!("HTTP status {code}")),
        other => Failure::Again(other.to_string()),
    })?;
    if response.status() != 206 {
        // The server sends the file from its start.
        partial.set_len(0)?;
        done = 0;
    }
    partial.seek(SeekFrom::Start(done))?;

    // One byte more than expected is enough to notice a wrong file.
    let mut body = response
        .into_body()
        .into_reader()
        .take(file.size - done + 1);
    let mut block = vec![0; 1 << 18];
    loop {
        progress(DownloadProgress {
            name: file.name,
            done,
            total: file.size,
        });
        let count = match body.read(&mut block) {
            Ok(count) => count,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(Failure::Again(e.to_string())),
        };
        if count == 0 {
            break;
        }
        partial.write_all(&block[..count])?;
        done += count as u64;
        if done > file.size {
            partial.set_len(0)?;
            return Err(Failure::Final("the file is larger than expected".into()));
        }
    }
    if done < file.size {
        return Err(Failure::Again(format!(
            "the connection ended after {done} of {} bytes",
            file.size
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::mpsc;

    use super::*;

    const CONTENT: &[u8] = b"0123456789abcdefghij";
    const CONTENT_SHA256: &str = "6bc14bdc4517a7a682c6910de2e2946eb8e1ecd04090728fef6d092a7ceb62c5";

    /// Serves the replies one after another, one connection each, and reports
    /// the `Range` header of every request.
    fn serve(replies: Vec<Vec<u8>>) -> (&'static str, mpsc::Receiver<Option<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let (sender, ranges) = mpsc::channel();
        std::thread::spawn(move || {
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut range = None;
                for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                    let line = line.unwrap().to_ascii_lowercase();
                    if let Some(value) = line.strip_prefix("range: ") {
                        range = Some(value.to_owned());
                    }
                    if line.is_empty() {
                        break;
                    }
                }
                sender.send(range).unwrap();
                stream.write_all(&reply).unwrap();
            }
        });
        (url.leak(), ranges)
    }

    fn reply(status: &str, length: usize, body: &[u8]) -> Vec<u8> {
        let head =
            format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
        [head.as_bytes(), body].concat()
    }

    fn remote(url: &'static str) -> RemoteFile {
        RemoteFile {
            name: "test file",
            url,
            size: CONTENT.len() as u64,
            sha256: CONTENT_SHA256,
        }
    }

    #[test]
    fn downloads_once_and_reports_progress() {
        let (url, ranges) = serve(vec![reply("200 OK", 20, CONTENT)]);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("new folder/file.bin");
        let mut seen = Vec::new();
        ensure(&remote(url), &path, &mut |p| seen.push(p)).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), CONTENT);
        assert!(!partial_path(&path).exists());
        assert_eq!(ranges.recv().unwrap(), None);
        assert_eq!((seen[0].done, seen[0].total), (0, 20));
        assert_eq!(seen.last().unwrap().done, 20);
        // The server is gone, so this can only succeed without it.
        ensure(&remote(url), &path, &mut |_| panic!("downloaded again")).unwrap();
    }

    #[test]
    fn resumes_after_a_broken_connection() {
        let (url, ranges) = serve(vec![
            reply("200 OK", 20, &CONTENT[..7]),
            reply("206 Partial Content", 13, &CONTENT[7..]),
        ]);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file.bin");
        ensure(&remote(url), &path, &mut |_| {}).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), CONTENT);
        assert_eq!(ranges.recv().unwrap(), None);
        assert_eq!(ranges.recv().unwrap().as_deref(), Some("bytes=7-"));
    }

    #[test]
    fn starts_over_when_the_server_cannot_resume() {
        let (url, _ranges) = serve(vec![reply("200 OK", 20, CONTENT)]);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file.bin");
        std::fs::write(partial_path(&path), b"left over").unwrap();
        ensure(&remote(url), &path, &mut |_| {}).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), CONTENT);
    }

    #[test]
    fn replaces_damaged_files() {
        // Both the finished file and a complete partial one are wrong.
        let (url, ranges) = serve(vec![reply("200 OK", 20, CONTENT)]);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file.bin");
        std::fs::write(&path, b"damaged").unwrap();
        std::fs::write(partial_path(&path), [b'x'; 20]).unwrap();
        ensure(&remote(url), &path, &mut |_| {}).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), CONTENT);
        assert_eq!(ranges.recv().unwrap(), None);
    }

    #[test]
    fn never_keeps_a_file_with_the_wrong_checksum() {
        let wrong = reply("200 OK", 20, &[b'x'; 20]);
        let (url, ranges) = serve(vec![wrong; 3]);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file.bin");
        let error = ensure(&remote(url), &path, &mut |_| {}).unwrap_err();
        assert!(error.to_string().contains("checksum"), "{error}");
        assert!(!path.exists());
        assert_eq!(ranges.iter().count(), 3);
    }

    #[test]
    fn rejects_a_file_that_is_too_large() {
        let (url, _ranges) = serve(vec![reply("200 OK", 21, b"0123456789abcdefghijk")]);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file.bin");
        let error = ensure(&remote(url), &path, &mut |_| {}).unwrap_err();
        assert!(error.to_string().contains("larger"), "{error}");
        assert!(!path.exists());
    }

    #[test]
    fn a_missing_page_is_not_asked_for_twice() {
        let (url, ranges) = serve(vec![reply("404 Not Found", 0, b"")]);
        let folder = tempfile::tempdir().unwrap();
        let error = ensure(&remote(url), &folder.path().join("f"), &mut |_| {}).unwrap_err();
        assert!(error.to_string().contains("404"), "{error}");
        assert_eq!(ranges.iter().count(), 1);
    }

    #[test]
    fn without_a_network_the_error_names_the_path_and_the_address() {
        // Nothing listens on this port once the listener is dropped.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap()).leak();
        drop(listener);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file.bin");
        let error = ensure(&remote(url), &path, &mut |_| {})
            .unwrap_err()
            .to_string();
        assert!(error.contains(&*path.to_string_lossy()), "{error}");
        assert!(error.contains(&*url), "{error}");
        assert!(error.contains("not found"), "{error}");
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let blocked = folder.path().join("a file");
        std::fs::write(&blocked, b"").unwrap();
        let path = blocked.join("model.onnx");
        let error = ensure(&remote("http://127.0.0.1:1/"), &path, &mut |_| {}).unwrap_err();
        assert!(error.to_string().contains("model.onnx"), "{error}");
    }
}
