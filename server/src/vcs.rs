//! Read-only repository intake for the local Web process. Never checks out Git or runs source.
use crate::{Error, Import, Repository, Result, Snapshot, VcsOrigin, VcsSystem, archive, slug};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use url::Url;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

const LIMIT: Error = Error::Invalid(
    "リポジトリ取込の時間・容量上限を超えました。範囲を絞ったフォルダーまたは ZIP を使ってください",
);
const FAILED: Error = Error::Invalid(
    "リポジトリから取得できません。URL・アクセス権・指定した版を確認してください。認証が必要な場合は、取得済みのフォルダーまたは ZIP を使ってください",
);
const SCRATCH_BYTES: u64 = 256 * 1024 * 1024;
const SCRATCH_ENTRIES: usize = 24_000;
static IMPORTING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResolvedFrom {
    /// Local Web display only; never sent to the Agent or an export.
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fetch {
    pub source_set_id: String,
    pub system: VcsSystem,
    pub url: String,
    pub revision: Option<String>,
    #[serde(default)]
    pub cp932: bool,
}

fn remote_url(system: &VcsSystem, input: &str) -> Result<Url> {
    const BAD: Error = Error::Invalid(
        "認証情報・クエリ・フラグメントを含まないリポジトリ URL を指定してください（Git: HTTPS、SVN: HTTPS または svn://）",
    );
    let input = input.trim();
    let Some((scheme, rest)) = input.split_once("://") else {
        return Err(BAD);
    };
    if !(scheme == "https" || *system == VcsSystem::Svn && scheme == "svn")
        || input.len() > 2048
        || input.contains(['\\', '?', '#'])
        || input.chars().any(|c| c.is_control() || c.is_whitespace())
        || rest
            .split('/')
            .next()
            .is_none_or(|host| host.is_empty() || host.contains('@'))
    {
        return Err(BAD);
    }
    let u = Url::parse(input).map_err(|_| BAD)?;
    if u.host().is_none()
        || u.path().is_empty()
        || u.path() == "/"
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return Err(BAD);
    }
    Ok(u)
}

struct Permit;
impl Permit {
    fn acquire() -> Result<Self> {
        IMPORTING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self)
            .map_err(|_| Error::Invalid("別のリポジトリを取込中です"))
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        IMPORTING.store(false, Ordering::Release);
    }
}

struct Scratch(PathBuf);
impl Scratch {
    fn create() -> Result<Self> {
        let path = std::env::temp_dir().join(format!("genzu-vcs-{}", uuid::Uuid::new_v4()));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path).map_err(|_| Error::Unavailable)?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn budget(root: &Path) -> Result<()> {
    let (mut count, mut bytes) = (0, 0u64);
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(Error::Unavailable),
        };
        for entry in entries {
            let f = entry.map_err(|_| Error::Unavailable)?;
            count += 1;
            if count > SCRATCH_ENTRIES {
                return Err(LIMIT);
            }
            // Entries may be renamed as Git finalizes packs.
            let meta = match f.path().symlink_metadata() {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Err(Error::Unavailable),
            };
            if meta.is_dir() {
                dirs.push(f.path());
            }
            if meta.is_file() {
                bytes = bytes.saturating_add(meta.len());
                if bytes > SCRATCH_BYTES {
                    return Err(LIMIT);
                }
            }
        }
    }
    Ok(())
}

struct Session {
    temp: Scratch,
    deadline: Instant,
}
impl Session {
    fn new() -> Result<Self> {
        let temp = Scratch::create()?;
        fs::create_dir(temp.0.join("config")).map_err(|_| Error::Unavailable)?;
        File::create(temp.0.join("empty.gitconfig")).map_err(|_| Error::Unavailable)?;
        Ok(Self {
            temp,
            deadline: Instant::now() + Duration::from_secs(90),
        })
    }

    fn exec(&self, system: &VcsSystem, args: &[&str], output_cap: u64) -> Result<Vec<u8>> {
        let out = self.temp.0.join("command-output");
        let handle = File::create(&out).map_err(|_| Error::Unavailable)?;
        let git = *system == VcsSystem::Git;
        let bin = if git { "git" } else { "svn" };
        let mut cmd = Command::new(bin);
        cmd.current_dir(&self.temp.0)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(handle)
            .stderr(Stdio::null());
        // Allow only environment necessary to locate installed clients and use the
        // machine's TLS anchors and proxy. Do not inherit Git/SVN config or auth.
        for key in [
            "PATH",
            "SYSTEMROOT",
            "SystemRoot",
            "WINDIR",
            "COMSPEC",
            "PATHEXT",
            "HTTPS_PROXY",
            "https_proxy",
            "HTTP_PROXY",
            "http_proxy",
            "ALL_PROXY",
            "all_proxy",
            "NO_PROXY",
            "no_proxy",
            "SSL_CERT_FILE",
            "SSL_CERT_DIR",
        ] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        cmd.env("HOME", &self.temp.0)
            .env("USERPROFILE", &self.temp.0);
        if git {
            cmd.env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", self.temp.0.join("empty.gitconfig"))
                .env("GIT_TERMINAL_PROMPT", "0")
                .args([
                    "-c",
                    "protocol.allow=never",
                    "-c",
                    "protocol.https.allow=always",
                    "-c",
                    "http.followRedirects=false",
                    "-c",
                    "core.hooksPath=no-hooks",
                    "-c",
                    "credential.helper=",
                    "-c",
                    "gc.auto=0",
                ]);
            if let Some(ca) = std::env::var_os("SSL_CERT_FILE") {
                cmd.env("GIT_SSL_CAINFO", ca);
            }
        }
        if !git {
            cmd.args(["--non-interactive", "--no-auth-cache", "--config-dir"])
                .arg(self.temp.0.join("config"));
        }
        cmd.args(args);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Error::Invalid(if git {
                    "この PC に Git CLI が見つかりません"
                } else {
                    "この PC に Subversion CLI が見つかりません"
                })
            } else {
                Error::Unavailable
            }
        })?;
        let outcome = loop {
            if Instant::now() >= self.deadline {
                break Err(LIMIT);
            }
            if let Err(err) = budget(&self.temp.0) {
                break Err(err);
            }
            if out
                .metadata()
                .map_err(|_| Error::Unavailable)
                .map(|m| m.len())
                .unwrap_or(output_cap + 1)
                > output_cap
            {
                break Err(LIMIT);
            }
            match child.try_wait() {
                Ok(Some(s)) => break if s.success() { Ok(()) } else { Err(FAILED) },
                Ok(None) => thread::sleep(Duration::from_millis(120)),
                Err(_) => break Err(Error::Unavailable),
            }
        };
        if outcome.is_err() {
            // Stop the command and its helpers (e.g. git-remote-https) on Unix.
            #[cfg(unix)]
            // SAFETY: child was started in its own process group; only that group is signalled.
            unsafe {
                libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        outcome?;
        let f = File::open(out).map_err(|_| Error::Unavailable)?;
        let mut buf = Vec::new();
        f.take(output_cap + 1)
            .read_to_end(&mut buf)
            .map_err(|_| Error::Unavailable)?;
        if buf.len() as u64 > output_cap {
            return Err(LIMIT);
        }
        Ok(buf)
    }
}

fn small_text(data: Vec<u8>) -> Result<String> {
    String::from_utf8(data)
        .map(|s| s.trim().to_owned())
        .map_err(|_| FAILED)
}

fn svn_zip(dir: &Path) -> Result<Vec<u8>> {
    // Bounds apply before creating the in-memory ZIP; no exported link is followed.
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut stack = vec![dir.to_owned()];
    let mut total = 0u64;
    let mut count = 0usize;
    while let Some(current) = stack.pop() {
        for entry in fs::read_dir(&current).map_err(|_| FAILED)? {
            let entry = entry.map_err(|_| FAILED)?;
            count += 1;
            if count > crate::MAX_FILES * 2 {
                return Err(LIMIT);
            }
            let p = entry.path();
            let meta = p.symlink_metadata().map_err(|_| FAILED)?;
            if meta.is_dir() {
                stack.push(p);
                continue;
            }
            if !meta.is_file() {
                return Err(Error::Invalid(
                    "SVN にリンクまたは特殊ファイルが含まれています",
                ));
            }
            total = total.saturating_add(meta.len());
            if total > crate::MAX_SOURCE_BYTES as u64 {
                return Err(LIMIT);
            }
            let rel = p.strip_prefix(dir).map_err(|_| FAILED)?;
            let name = rel
                .iter()
                .map(|s| s.to_str().ok_or(FAILED))
                .collect::<Result<Vec<_>>>()?
                .join("/");
            writer.start_file(name, options).map_err(|_| FAILED)?;
            let mut body = Vec::new();
            File::open(&p)
                .map_err(|_| FAILED)?
                .take(meta.len() + 1)
                .read_to_end(&mut body)
                .map_err(|_| FAILED)?;
            if body.len() as u64 != meta.len() {
                return Err(FAILED);
            }
            writer.write_all(&body).map_err(|_| FAILED)?;
        }
    }
    let bytes = writer.finish().map_err(|_| FAILED)?.into_inner();
    if bytes.len() > archive::MAX_ARCHIVE_BYTES {
        return Err(LIMIT);
    }
    Ok(bytes)
}

pub fn import(repo: &Repository, project: &str, input: Fetch) -> Result<Snapshot> {
    slug(project)?;
    let _permit = Permit::acquire()?;
    repo.import(project, retrieve(input)?)
}

fn retrieve(input: Fetch) -> Result<Import> {
    slug(&input.source_set_id)?;
    let url = remote_url(&input.system, &input.url)?;
    let remote = url.as_str();
    let mut origin = VcsOrigin {
        source_set_id: input.source_set_id,
        system: input.system,
        revision: input.revision.unwrap_or_default(),
        resolved_from: None,
    };
    if !origin.revision.is_empty() {
        origin.normalize()?;
    }
    let session = Session::new()?;
    let run = |args: &[&str]| session.exec(&origin.system, args, 4096);
    let (bytes, revision, branch) = match origin.system {
        VcsSystem::Git => {
            let (rev, branch) = if origin.revision.is_empty() {
                run(&[
                    "clone",
                    "--bare",
                    "--depth=1",
                    "--single-branch",
                    "--no-tags",
                    "--no-recurse-submodules",
                    "--",
                    remote,
                    "repository",
                ])?;
                let branch = small_text(run(&[
                    "-C",
                    "repository",
                    "symbolic-ref",
                    "--short",
                    "HEAD",
                ])?)?;
                if branch.chars().any(char::is_control) || branch.len() > 512 {
                    return Err(FAILED);
                }
                ("HEAD", Some(branch))
            } else {
                let format = if origin.revision.len() == 64 {
                    "--object-format=sha256"
                } else {
                    "--object-format=sha1"
                };
                run(&["init", "--bare", "--template=", format, "repository"])?;
                run(&[
                    "-C",
                    "repository",
                    "fetch",
                    "--depth=1",
                    "--no-tags",
                    "--no-recurse-submodules",
                    "--",
                    remote,
                    &origin.revision,
                ])?;
                ("FETCH_HEAD", None)
            };
            let revision = small_text(run(&[
                "-C",
                "repository",
                "rev-parse",
                "--verify",
                &format!("{rev}^{{commit}}"),
            ])?)?;
            if !origin.revision.is_empty() && origin.revision != revision {
                return Err(FAILED);
            }
            let bytes = session.exec(
                &origin.system,
                &["-C", "repository", "archive", "--format=zip", &revision],
                archive::MAX_ARCHIVE_BYTES as u64,
            )?;
            (bytes, revision, branch)
        }
        VcsSystem::Svn => {
            let requested = if origin.revision.is_empty() {
                "HEAD"
            } else {
                &origin.revision
            };
            let peg = format!("{remote}@{requested}");
            let revision = small_text(run(&[
                "info",
                "--show-item",
                "revision",
                "--revision",
                requested,
                "--",
                &peg,
            ])?)?;
            let actual = small_text(run(&[
                "info",
                "--show-item",
                "kind",
                "--revision",
                &revision,
                "--",
                &format!("{remote}@{revision}"),
            ])?)?;
            if actual != "dir" || (!origin.revision.is_empty() && origin.revision != revision) {
                return Err(Error::Invalid(
                    "SVN の対象は指定版のディレクトリー URL にしてください",
                ));
            }
            run(&[
                "export",
                "--quiet",
                "--ignore-externals",
                "--ignore-keywords",
                "--revision",
                &revision,
                "--",
                &format!("{remote}@{revision}"),
                "export",
            ])?;
            let bytes = svn_zip(&session.temp.0.join("export"))?;
            (bytes, revision, None)
        }
    };
    origin.revision = revision;
    origin.normalize()?;
    origin.resolved_from = Some(ResolvedFrom {
        url: url.into(),
        branch,
    });
    let mut input = archive::decode_zip(&origin.source_set_id, &bytes, input.cp932)?;
    input.vcs_origins.push(origin);
    Ok(input)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_repository_transports_without_url_credentials() {
        for bad in [
            "file:///repo",
            "git@host:x",
            "https://user@host/repo",
            "https://host/repo?token=x",
            "https://host/repo#revision",
            "https:///repo",
            "https://host\\path/repo",
            "svn+ssh://host/repo",
            "http://host/repo",
        ] {
            assert!(remote_url(&VcsSystem::Git, bad).is_err(), "{bad}");
        }
        assert!(remote_url(&VcsSystem::Git, "https://example.test/org/repo.git").is_ok());
        assert!(remote_url(&VcsSystem::Svn, "svn://example.test/repo/trunk").is_ok());
        assert!(remote_url(&VcsSystem::Git, "svn://example.test/repo").is_err());
    }
}
