//! Downloads model files from the Hugging Face Hub into the cache that its tools share.
//!
//! Written from the Hub's description of the cache layout. A repository directory holds
//! `blobs/<hash>` with the content, `snapshots/<commit>/<file>` linking to it, and `refs/main` with
//! the commit.

use std::error::Error;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Duration;

use reqwest::header::RANGE;
use reqwest::{Client, StatusCode};
use ring::digest::{Context, SHA256};

use super::http_client_builder;

/// Every process that loads the model checks files up to this size, and only the size of others.
const CHEAP_TO_CHECK: u64 = 1 << 20;

/// A server that sends nothing for this long ends the download. The next one continues it.
const STALLED: Duration = Duration::from_secs(60);

/// Receives the state of one file while it downloads.
pub(super) trait DownloadProgress {
    fn init(&mut self, size: usize, filename: &str);
    fn update(&mut self, size: usize);
    fn finish(&mut self);
}

/// A file of a model repository with every content that was published under its name.
pub(super) struct ModelFile {
    pub(super) name: &'static str,
    /// The current content comes first.
    pub(super) contents: &'static [KnownContent],
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct KnownContent {
    pub(super) size: u64,
    pub(super) sha256: &'static str,
    /// The name that the Hub gives this content: a Git object, or the SHA-256 of a large file.
    pub(super) blob: &'static str,
}

struct Hub<'a> {
    client: Client,
    url: &'a str,
    token: Option<String>,
    repository_dir: &'a Path,
    commits: [&'a str; 2],
}

/// Downloads those of `files` that are missing or damaged, and checks their content.
///
/// They go to the snapshot of the first of `commits`. The second one is asked for a file whose
/// content is wrong in the first. `url` is the address of all commits.
pub(super) fn download_files<P: DownloadProgress>(
    url: &str,
    repository_dir: &Path,
    commits: [&str; 2],
    files: &[ModelFile],
    progress: impl Fn() -> P + Sync,
) -> Result<(), String> {
    let download = || async {
        let hub = Hub {
            client: http_client_builder().read_timeout(STALLED).build().map_err(|error| {
                format!(
                    "HTTPS needs the CA certificates of this system, and they could not be loaded. \
                     Install them, for example with the package ca-certificates, or point \
                     SSL_CERT_FILE to a file with them ({})",
                    root_cause(&error)
                )
            })?,
            url,
            token: saved_token(),
            repository_dir,
            commits,
        };
        for file in files {
            hub.download(file, progress())
                .await
                .map_err(|error| format!("failed to download {}: {error}", file.name))?;
        }
        Ok(())
    };
    // The caller may already run inside an async runtime, which cannot block on a second one.
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(io_error)?
                    .block_on(download())
            })
            .join()
            .map_err(|_| "download thread panicked".to_owned())?
    })
}

impl Hub<'_> {
    async fn download(
        &self,
        file: &ModelFile,
        mut progress: impl DownloadProgress,
    ) -> Result<(), String> {
        let blobs = self.repository_dir.join("blobs");
        let snapshot = self.repository_dir.join("snapshots").join(self.commits[0]);
        let refs = self.repository_dir.join("refs");
        for directory in [&blobs, &snapshot, &refs] {
            fs::create_dir_all(directory).map_err(io_error)?;
        }
        let target = snapshot.join(file.name);
        let expected = &file.contents[0];
        let lock =
            File::create(blobs.join(expected.blob).with_extension("lock")).map_err(io_error)?;
        lock.lock().map_err(io_error)?;

        progress.init(expected.size as usize, file.name);
        if file.content_of(&target).map_err(io_error)?.is_none() {
            let blob = blobs.join(expected.blob);
            let mut content = expected;
            // With several contents, only the server knows which one belongs to this commit.
            if file.contents.len() > 1 || file.content_of(&blob).map_err(io_error)?.is_none() {
                let part = blob.with_extension("part");
                content = self.fetch(file, &part, &mut progress).await?;
                fs::rename(&part, blobs.join(content.blob)).map_err(io_error)?;
            }
            link(&blobs, content.blob, &target).map_err(io_error)?;
        }
        progress.finish();
        fs::write(refs.join("main"), self.commits[0]).map_err(io_error)
    }

    /// Completes `part`, which may hold the start of the file from an interrupted download.
    async fn fetch(
        &self,
        file: &ModelFile,
        part: &Path,
        progress: &mut impl DownloadProgress,
    ) -> Result<&'static KnownContent, String> {
        for commit in self.commits {
            if file.content_of(part).map_err(io_error)?.is_none() {
                let url = format!("{}/{commit}/{}", self.url, file.name);
                self.append(&url, part, progress).await?;
            }
            if let Some(content) = file.content_of(part).map_err(io_error)? {
                return Ok(content);
            }
            fs::remove_file(part).map_err(io_error)?;
            progress.init(file.contents[0].size as usize, file.name);
        }
        Err("the content does not match the known checksum, after 2 attempts".to_owned())
    }

    async fn append(
        &self,
        url: &str,
        part: &Path,
        progress: &mut impl DownloadProgress,
    ) -> Result<(), String> {
        let have = fs::metadata(part).map_or(0, |metadata| metadata.len());
        let mut request = self.client.get(url).header(RANGE, format!("bytes={have}-"));
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let mut response = request.send().await.map_err(request_error)?;
        let status = response.status();
        // The part is longer than the file on this server. Its checksum will not match.
        if status == StatusCode::RANGE_NOT_SATISFIABLE && have > 0 {
            return Ok(());
        }
        if !status.is_success() {
            return Err(format!("request error: http status: {}", status.as_u16()));
        }
        let resumed = have > 0 && status == StatusCode::PARTIAL_CONTENT;
        let mut output = if resumed {
            progress.update(have as usize);
            OpenOptions::new().append(true).open(part)
        } else {
            File::create(part)
        }
        .map_err(io_error)?;
        while let Some(bytes) = response.chunk().await.map_err(request_error)? {
            output.write_all(&bytes).map_err(io_error)?;
            progress.update(bytes.len());
        }
        Ok(())
    }
}

impl ModelFile {
    /// Whether loading `path` would fail or give wrong vectors, as far as a cheap check can tell.
    pub(super) fn is_damaged(&self, path: &Path) -> io::Result<bool> {
        let size = fs::metadata(path)?.len();
        if size > CHEAP_TO_CHECK {
            return Ok(self.contents.iter().all(|content| content.size != size));
        }
        Ok(self.content_of(path)?.is_none())
    }

    /// Which of the published contents `path` holds, if any.
    pub(super) fn content_of(&self, path: &Path) -> io::Result<Option<&'static KnownContent>> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let size = file.metadata()?.len();
        if !self.contents.iter().any(|content| content.size == size) {
            return Ok(None);
        }
        let sha256 = sha256(file)?;
        Ok(self
            .contents
            .iter()
            .find(|content| content.size == size && content.sha256 == sha256))
    }
}

fn sha256(mut file: File) -> io::Result<String> {
    let mut context = Context::new(&SHA256);
    let mut buffer = vec![0; 1 << 16];
    loop {
        match file.read(&mut buffer)? {
            0 => break,
            length => context.update(&buffer[..length]),
        }
    }
    let digest = context.finish();
    Ok(digest.as_ref().iter().map(|b| format!("{b:02x}")).collect())
}

/// Points `target` at the blob. Without symbolic links, as on most Windows machines, it is moved.
fn link(blobs: &Path, blob: &str, target: &Path) -> io::Result<()> {
    // Another link, or a file with other content.
    let _ = fs::remove_file(target);
    let relative = Path::new("../../blobs").join(blob);
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(relative, target);
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_file(relative, target);
    linked.or_else(|_| fs::rename(blobs.join(blob), target))
}

/// The token that `hf auth login` saves, for mirrors that need one.
fn saved_token() -> Option<String> {
    let home = std::env::home_dir()?;
    let token = fs::read_to_string(home.join(".cache").join("huggingface").join("token")).ok()?;
    let token = token.trim();
    (!token.is_empty()).then(|| token.to_owned())
}

fn io_error(error: io::Error) -> String {
    format!("I/O error {error}")
}

fn request_error(error: reqwest::Error) -> String {
    format!("request error: {}", root_cause(&error))
}

/// The cause that the user can act on, such as a refused connection.
fn root_cause(error: &dyn Error) -> &dyn Error {
    let mut cause = error;
    while let Some(next) = cause.source() {
        cause = next;
    }
    cause
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::path::PathBuf;

    use super::*;

    const FILE: ModelFile = ModelFile {
        name: "model.onnx",
        contents: &[KnownContent {
            size: 13,
            sha256: "ea158b984059338f1194f4e1c0dba365ab4ba0ecfe60c3ace3a2b9b7376caec3",
            blob: "abc123",
        }],
    };
    const GOOD: &str = "model content";
    const BAD: &str = "model c0ntent";

    struct Silent;

    impl DownloadProgress for Silent {
        fn init(&mut self, _: usize, _: &str) {}
        fn update(&mut self, _: usize) {}
        fn finish(&mut self) {}
    }

    /// Downloads `FILE` from a server that gives these answers, and returns the requests.
    fn download(directory: &Path, answers: &[(&str, &str)]) -> (Result<(), String>, Vec<String>) {
        let server = TcpListener::bind("127.0.0.1:0").expect("loopback should bind");
        let url = format!("http://{}", server.local_addr().expect("address"));
        std::thread::scope(|scope| {
            let requests = scope.spawn(|| {
                let serve = |(status, body): &(&str, &str)| {
                    let (mut stream, _) = server.accept().expect("request");
                    let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
                    let path = lines.next().and_then(|line| line.split(' ').nth(1).map(str::to_owned));
                    let range = lines.find_map(|line| line.strip_prefix("range: ").map(str::to_owned));
                    write!(
                        stream,
                        "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .expect("answer");
                    format!("{} {}", path.unwrap_or_default(), range.unwrap_or_default())
                };
                answers.iter().map(serve).collect()
            });
            let result = download_files(&url, directory, ["c0ff33", "abcdef"], &[FILE], || Silent);
            (result, requests.join().expect("server"))
        })
    }

    fn cache_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("frigg-{name}-{}", uuid::Uuid::now_v7()))
    }

    #[test]
    fn local_download_replaces_wrong_content() {
        let directory = cache_dir("download-replace");
        let snapshot = directory.join("snapshots/c0ff33/model.onnx");
        fs::create_dir_all(snapshot.parent().expect("parent")).expect("snapshot");
        fs::write(&snapshot, BAD).expect("damaged file");
        assert!(FILE.is_damaged(&snapshot).expect("check"));

        let answers = [("200 OK", BAD), ("200 OK", GOOD)];
        let (result, requests) = download(&directory, &answers);
        assert_eq!(result, Ok(()));
        assert_eq!(
            requests,
            ["/c0ff33/model.onnx bytes=0-", "/abcdef/model.onnx bytes=0-"]
        );
        assert_eq!(fs::read_to_string(&snapshot).expect("snapshot"), GOOD);
        assert!(!FILE.is_damaged(&snapshot).expect("check"));
        // Nothing is left to do.
        assert_eq!(download(&directory, &[]).0, Ok(()));
        assert_eq!(
            fs::read_to_string(directory.join("refs/main")).expect("ref"),
            "c0ff33"
        );
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn local_download_refuses_wrong_content() {
        let directory = cache_dir("download-refuse");
        let (result, _) = download(&directory, &[("200 OK", BAD), ("200 OK", BAD)]);

        assert!(result.is_err_and(|error| error.contains("checksum")));
        assert!(!directory.join("snapshots/c0ff33/model.onnx").exists());
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn local_download_continues_a_part() {
        let directory = cache_dir("download-continue");
        fs::create_dir_all(directory.join("blobs")).expect("blobs");
        let part = directory.join("blobs/abc123.part");

        fs::write(&part, &GOOD[..5]).expect("part");
        let (result, requests) = download(&directory, &[("206 Partial Content", &GOOD[5..])]);
        assert_eq!(result, Ok(()));
        assert_eq!(requests, ["/c0ff33/model.onnx bytes=5-"]);

        // Complete, but never renamed: nothing is left to ask for.
        fs::rename(directory.join("blobs/abc123"), &part).expect("part");
        assert_eq!(download(&directory, &[]).0, Ok(()));

        // The server has a shorter file than the part.
        fs::remove_file(directory.join("blobs/abc123")).expect("blob");
        fs::write(&part, &BAD[..12]).expect("part");
        let answers = [("416 Range Not Satisfiable", ""), ("200 OK", GOOD)];
        let (result, requests) = download(&directory, &answers);
        assert_eq!(result, Ok(()));
        assert_eq!(
            requests,
            [
                "/c0ff33/model.onnx bytes=12-",
                "/abcdef/model.onnx bytes=0-"
            ]
        );
        let _ = fs::remove_dir_all(directory);
    }
}
