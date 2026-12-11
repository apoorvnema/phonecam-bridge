//! The phone's files over adb: list a folder, copy between PC and phone (`adb pull` / `adb push`),
//! and copy, move, rename, delete and create on the phone (toybox `cp`, `mv`, `rm`, `mkdir`, all
//! present on Android 10). Paths on the phone are always shell-quoted; transfers pass them as plain
//! adb arguments, which adb sends over its sync protocol unquoted.

use crate::{Adb, AdbError, Result};
use std::path::{Path, PathBuf};

/// How often a running transfer reports its progress.
pub const POLL: std::time::Duration = std::time::Duration::from_millis(500);

/// Where the file browser starts: the shared storage the user sees in the phone's own file app.
pub const HOME: &str = "/sdcard";

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Dir,
    File,
    /// A device node, socket or pipe: shown, never opened.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
    /// Bytes (0 for folders' own size, which is meaningless).
    pub size: u64,
    /// As the phone prints it: `YYYY-MM-DD HH:MM`, phone local time.
    pub modified: String,
}

impl Adb {
    /// The folder's entries, folders first, then by name (case-insensitive). Symlinks are followed,
    /// so a link to a folder lists as a folder; broken links are left out.
    pub fn list_dir(&self, dir: &str) -> Result<Vec<Entry>> {
        // `2>&1; true`: one unreadable entry must not fail the whole listing; parse_ls sorts the
        // error lines out.
        let cmd = format!("ls -lAL {} 2>&1; true", quote(&as_dir(dir)));
        let text = self.run(&["shell", &cmd])?;
        let (mut entries, errors) = parse_ls(&text);
        if entries.is_empty() {
            if let Some(e) = errors.into_iter().next() {
                return Err(AdbError::Refused(e));
            }
        }
        entries.sort_by(|a, b| {
            (a.kind != EntryKind::Dir)
                .cmp(&(b.kind != EntryKind::Dir))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(entries)
    }

    /// Copies a phone file or folder into `local_dir`, under a name not used there yet. Returns the
    /// new path on the PC.
    /// `copied` is called about every [`POLL`] with the bytes that have arrived so far.
    pub fn pull(
        &self,
        remote: &str,
        local_dir: &Path,
        mut copied: impl FnMut(u64),
    ) -> Result<PathBuf> {
        let target = unique_local(local_dir, base_name(remote));
        let target_s = target.to_string_lossy();
        self.run_watched(&["pull", remote, &target_s], || copied(local_size(&target)))?;
        Ok(target)
    }

    /// Copies a PC file or folder into the phone folder `remote_dir`, under a name not used there
    /// yet. Returns the new path on the phone. Files are announced to the media scanner, so photos
    /// and videos show up in the phone's gallery.
    /// `copied` is called about every [`POLL`] with the bytes that have arrived on the phone.
    pub fn push(
        &self,
        local: &Path,
        remote_dir: &str,
        mut copied: impl FnMut(u64),
    ) -> Result<String> {
        let name = local
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| AdbError::Parse(format!("no file name in {}", local.display())))?;
        let taken = self.names_in(remote_dir)?;
        let target = join(
            remote_dir,
            &unique_name(&name, |n| taken.iter().any(|t| t == n)),
        );
        let local_s = local.to_string_lossy();
        self.run_watched(&["push", &local_s, &target], || {
            if let Ok(n) = self.remote_size(&target) {
                copied(n);
            }
        })?;
        if local.is_file() {
            self.media_scan(&target);
        }
        Ok(target)
    }

    /// Deletes files and folders (with everything inside) on the phone.
    pub fn remove(&self, paths: &[String]) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        self.shell_checked(&format!("rm -rf -- {}", quote_all(paths)))
    }

    /// Moves (`cut == true`) or copies phone files and folders into `dir`. A copy into a folder
    /// that already has the name gets `name (2)`; a move there fails instead, so nothing is ever
    /// overwritten. A folder can't go inside itself.
    /// `copied(index, bytes)` reports a copy's progress for item `index` (moves within the
    /// phone's storage are instant and report nothing).
    pub fn paste(
        &self,
        paths: &[String],
        dir: &str,
        cut: bool,
        mut copied: impl FnMut(usize, u64),
    ) -> Result<()> {
        let dir_slash = as_dir(dir);
        for p in paths {
            if dir_slash.starts_with(&as_dir(p)) {
                return Err(AdbError::Refused(format!(
                    "{} can't go inside itself.",
                    base_name(p)
                )));
            }
        }
        let mut taken = self.names_in(dir)?;
        for (i, p) in paths.iter().enumerate() {
            let name = base_name(p);
            if cut {
                if as_dir(&parent(p)) == dir_slash {
                    continue; // already here
                }
                if taken.iter().any(|t| t == name) {
                    return Err(AdbError::Refused(format!(
                        "{name} is already in this folder."
                    )));
                }
            }
            let target_name = unique_name(name, |n| taken.iter().any(|t| t == n));
            let target = join(dir, &target_name);
            let tool = if cut { "mv" } else { "cp -r" };
            let cmd = format!("{tool} -- {} {}", quote(p), quote(&target));
            if cut {
                self.shell_checked(&cmd)?;
            } else {
                self.run_watched(&["shell", &cmd], || {
                    if let Ok(n) = self.remote_size(&target) {
                        copied(i, n);
                    }
                })?;
            }
            taken.push(target_name);
        }
        Ok(())
    }

    /// Renames a file or folder within its folder.
    pub fn rename(&self, path: &str, new_name: &str) -> Result<String> {
        check_name(new_name)?;
        let dir = parent(path);
        if self.names_in(&dir)?.iter().any(|t| t == new_name) {
            return Err(AdbError::Refused(format!(
                "{new_name} is already in this folder."
            )));
        }
        let target = join(&dir, new_name);
        self.shell_checked(&format!("mv -- {} {}", quote(path), quote(&target)))?;
        Ok(target)
    }

    /// Creates a folder inside `dir`.
    pub fn make_dir(&self, dir: &str, name: &str) -> Result<String> {
        check_name(name)?;
        let target = join(dir, name);
        self.shell_checked(&format!("mkdir -- {}", quote(&target)))?;
        Ok(target)
    }

    /// Asks the media scanner to index one file (best effort; it only affects the gallery).
    fn media_scan(&self, path: &str) {
        let uri = format!("file://{path}");
        let cmd = format!(
            "am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d {} >/dev/null 2>&1",
            quote(&uri)
        );
        let _ = self.run(&["shell", &cmd]);
    }

    /// Bytes in a phone file, or in all files under a phone folder.
    pub fn remote_size(&self, path: &str) -> Result<u64> {
        let cmd = format!(
            "find {} -type f -exec stat -c %s {{}} + 2>/dev/null | awk '{{s+=$1}} END {{print s+0}}'",
            quote(path)
        );
        let out = self.run(&["shell", &cmd])?;
        out.trim()
            .parse()
            .map_err(|_| AdbError::Parse(format!("size {out:?}")))
    }

    /// Runs adb like [`Adb::run`], calling `tick` about every [`POLL`] until it ends.
    fn run_watched(&self, args: &[&str], mut tick: impl FnMut()) -> Result<String> {
        use std::io::Read;
        use std::process::Stdio;
        let spawn_err = |source| AdbError::Spawn {
            path: self.path.clone(),
            source,
        };
        let mut child = self
            .command(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(spawn_err)?;
        // Drained on their own threads, so a chatty adb can't fill a pipe and stall.
        let drain = |r: Option<Box<dyn Read + Send>>| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                if let Some(mut r) = r {
                    let _ = r.read_to_end(&mut buf);
                }
                String::from_utf8_lossy(&buf).into_owned()
            })
        };
        let out = drain(child.stdout.take().map(|r| Box::new(r) as _));
        let err = drain(child.stderr.take().map(|r| Box::new(r) as _));
        let status = loop {
            if let Some(status) = child.try_wait().map_err(spawn_err)? {
                break status;
            }
            std::thread::sleep(POLL);
            tick();
        };
        let stdout = out.join().unwrap_or_default();
        let stderr = err.join().unwrap_or_default();
        if status.success() {
            Ok(stdout)
        } else {
            Err(AdbError::Failed {
                args: args.join(" "),
                message: crate::first_non_empty(&stderr, &stdout),
            })
        }
    }

    fn names_in(&self, dir: &str) -> Result<Vec<String>> {
        Ok(self.list_dir(dir)?.into_iter().map(|e| e.name).collect())
    }

    /// Runs a shell command whose failure shows as a non-zero exit with a message on stderr.
    fn shell_checked(&self, cmd: &str) -> Result<()> {
        self.run(&["shell", cmd]).map(|_| ())
    }
}

/// Parses toybox `ls -lAL` output into entries plus its error lines (`ls: x: Permission denied`).
///
/// A line looks like `-rw-rw---- 1 root sdcard_rw 1234 2026-12-10 18:27 a name.jpg`. Device nodes
/// print `major, minor` where others print the size.
pub fn parse_ls(text: &str) -> (Vec<Entry>, Vec<String>) {
    let mut entries = Vec::new();
    let mut errors = Vec::new();
    for line in text.lines().map(|l| l.trim_end_matches('\r')) {
        if line.is_empty() || line.starts_with("total ") {
            continue;
        }
        if line.starts_with("ls:") {
            errors.push(line.trim_start_matches("ls:").trim().to_owned());
            continue;
        }
        let Some(kind) = line.chars().next().and_then(kind_of) else {
            continue;
        };
        // perms, links, owner, group, size (two fields for devices), date, time, then the name.
        let fields = if line.starts_with(['c', 'b']) { 8 } else { 7 };
        let Some((head, name)) = split_fields(line, fields) else {
            continue;
        };
        if name.is_empty() || name == "." || name == ".." {
            continue;
        }
        let size = if kind == EntryKind::File {
            head[4].parse().unwrap_or(0)
        } else {
            0
        };
        entries.push(Entry {
            name: name.to_owned(),
            kind,
            size,
            modified: format!("{} {}", head[fields - 2], head[fields - 1]),
        });
    }
    (entries, errors)
}

fn kind_of(c: char) -> Option<EntryKind> {
    match c {
        'd' => Some(EntryKind::Dir),
        '-' => Some(EntryKind::File),
        'c' | 'b' | 's' | 'p' | 'l' => Some(EntryKind::Other),
        _ => None,
    }
}

/// Splits off `n` whitespace-separated fields; the rest of the line (spaces kept) is the name.
fn split_fields(line: &str, n: usize) -> Option<(Vec<&str>, &str)> {
    let mut fields = Vec::with_capacity(n);
    let mut rest = line;
    for _ in 0..n {
        rest = rest.trim_start();
        let end = rest.find(char::is_whitespace)?;
        fields.push(&rest[..end]);
        rest = &rest[end..];
    }
    // Exactly one space separates the time from the name; a name may itself start with spaces.
    Some((fields, rest.strip_prefix(' ').unwrap_or(rest)))
}

/// Quotes one argument for the phone's shell.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn quote_all(paths: &[String]) -> String {
    paths.iter().map(|p| quote(p)).collect::<Vec<_>>().join(" ")
}

/// `dir/` so a symlinked folder (like `/sdcard`) lists its contents, not the link.
fn as_dir(dir: &str) -> String {
    format!("{}/", dir.trim_end_matches('/'))
}

/// Joins a phone folder and a name.
pub fn join(dir: &str, name: &str) -> String {
    format!("{}/{}", dir.trim_end_matches('/'), name)
}

/// The folder a phone path is in (`/` for top-level entries).
pub fn parent(path: &str) -> String {
    let t = path.trim_end_matches('/');
    match t.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => t[..i].into(),
    }
}

fn base_name(path: &str) -> &str {
    let t = path.trim_end_matches('/');
    t.rsplit('/').next().unwrap_or(t)
}

fn check_name(name: &str) -> Result<()> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(AdbError::Refused(format!("{name:?} isn't a valid name.")));
    }
    Ok(())
}

/// `name`, or `name (2).ext`, `name (3).ext`… whichever isn't taken.
pub fn unique_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_owned();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (2..)
        .map(|n| format!("{stem} ({n}){ext}"))
        .find(|candidate| !taken(candidate))
        .expect("an unused name exists")
}

/// Bytes in a PC file, or in all files under a PC folder (0 if it isn't there yet).
pub fn local_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::metadata(path) else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    std::fs::read_dir(path)
        .map(|entries| entries.flatten().map(|e| local_size(&e.path())).sum())
        .unwrap_or(0)
}

fn unique_local(dir: &Path, name: &str) -> PathBuf {
    dir.join(unique_name(name, |n| dir.join(n).exists()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LS: &str = "total 40\n\
drwxrwx--x 4 root sdcard_rw 4096 2026-12-01 09:05 Android\n\
drwxrwx--x 7 root sdcard_rw 4096 2026-12-10 18:27 DCIM\n\
-rw-rw---- 1 root sdcard_rw 1048576 2026-12-10 18:30 my clip.mp4\n\
-rw-rw---- 1 root sdcard_rw 12 2026-11-02 07:00 it's.txt\n\
crw-rw-rw- 1 root root 1, 3 2026-01-01 00:00 null\n\
ls: ./secret: Permission denied\n";

    #[test]
    fn parses_toybox_ls() {
        let (entries, errors) = parse_ls(LS);
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            ["Android", "DCIM", "my clip.mp4", "it's.txt", "null"]
        );
        assert_eq!(entries[1].kind, EntryKind::Dir);
        assert_eq!(entries[2].kind, EntryKind::File);
        assert_eq!(entries[2].size, 1_048_576);
        assert_eq!(entries[2].modified, "2026-12-10 18:30");
        assert_eq!(entries[4].kind, EntryKind::Other);
        assert_eq!(entries[4].modified, "2026-01-01 00:00");
        assert_eq!(errors, ["./secret: Permission denied"]);
    }

    #[test]
    fn parses_an_error_only_listing() {
        let (entries, errors) = parse_ls("ls: /data/: Permission denied\r\n");
        assert!(entries.is_empty());
        assert_eq!(errors, ["/data/: Permission denied"]);
    }

    #[test]
    fn quotes_for_the_phone_shell() {
        assert_eq!(quote("/sdcard/it's here"), r"'/sdcard/it'\''s here'");
        assert_eq!(quote("$(reboot)"), "'$(reboot)'");
    }

    #[test]
    fn phone_paths() {
        assert_eq!(join("/sdcard/", "a b"), "/sdcard/a b");
        assert_eq!(join("/", "sdcard"), "/sdcard");
        assert_eq!(parent("/sdcard/DCIM/x.jpg"), "/sdcard/DCIM");
        assert_eq!(parent("/sdcard"), "/");
        assert_eq!(parent("/sdcard/DCIM/"), "/sdcard");
        assert_eq!(base_name("/sdcard/DCIM/"), "DCIM");
        assert_eq!(as_dir("/"), "/");
        assert_eq!(as_dir("/sdcard"), "/sdcard/");
    }

    #[test]
    fn names_never_overwrite() {
        let taken = ["a.jpg", "a (2).jpg", "notes", ".hidden"];
        let is_taken = |n: &str| taken.contains(&n);
        assert_eq!(unique_name("b.jpg", is_taken), "b.jpg");
        assert_eq!(unique_name("a.jpg", is_taken), "a (3).jpg");
        assert_eq!(unique_name("notes", is_taken), "notes (2)");
        assert_eq!(unique_name(".hidden", is_taken), ".hidden (2)");
    }

    #[test]
    fn rejects_bad_names() {
        assert!(check_name("ok name.txt").is_ok());
        for bad in ["", ".", "..", "a/b"] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }
}
