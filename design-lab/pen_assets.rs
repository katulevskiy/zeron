// Read companions for a user-selected Pen project or explicit CLI path. Never grant
// chosen() access to siblings or let a service supply a filesystem path.
#[cfg(target_os = "linux")]
mod pen_assets {
    use base64::Engine as _;
    use serde_json::Value as Json;
    use std::collections::BTreeSet;
    use std::fs::File;
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::Path;

    const MB: u64 = 1024 * 1024;

    fn references(value: &Json, names: &mut BTreeSet<String>) {
        match value {
            Json::Array(xs) => xs.iter().for_each(|v| references(v, names)),
            Json::Object(xs) => {
                let (field, dir, types) = match value["type"].as_str() {
                    Some("image") => ("url", "images", &["png", "jpg", "jpeg", "webp", "gif"][..]),
                    Some("shader") => ("url", "shaders", &["glsl"][..]),
                    Some("script") => ("scriptUri", "scripts", &["js"][..]),
                    _ => ("", "", &[][..]),
                };
                if let Some(url) = value[field].as_str() {
                    let rel = url.strip_prefix("./").unwrap_or(url);
                    if let Some((folder, file)) = rel.split_once('/')
                        && folder == dir
                        && !file.starts_with('.')
                        && !file.contains(['/', '\\', ':'])
                        && !file.chars().any(char::is_control)
                        && types.contains(
                            &file
                                .rsplit('.')
                                .next()
                                .unwrap_or("")
                                .to_ascii_lowercase()
                                .as_str(),
                        )
                        && names.len() < 512
                    {
                        names.insert(url.to_owned());
                    }
                }
                xs.values().for_each(|v| references(v, names));
            }
            _ => {}
        }
    }

    // Pin each directory while reading its child. O_NOFOLLOW on both opens
    // prevents a project symlink (or a concurrent replacement) escaping it.
    fn child(dir: &File, name: &str, directory: bool) -> Option<File> {
        let path = format!("/proc/self/fd/{}/{name}", dir.as_raw_fd());
        let flags = 0o400000 | 0o4000 | if directory { 0o200000 } else { 0 }; // NOFOLLOW | NONBLOCK | DIRECTORY
        File::options()
            .read(true)
            .custom_flags(flags)
            .open(path)
            .ok()
    }

    #[allow(dead_code)] // Only the desktop picker needs the companions alone.
    pub(super) fn read(path: &Path) -> Option<Vec<(String, String)>> {
        project(path).map(|(_, files)| files)
    }

    pub(super) fn project(path: &Path) -> Option<(String, Vec<(String, String)>)> {
        let directory = path.parent()?;
        let parent = File::open(if directory.as_os_str().is_empty() {
            Path::new(".")
        } else {
            directory
        }).ok()?;
        let doc = child(&parent, path.file_name()?.to_str()?, false)?;
        let meta = doc.metadata().ok()?;
        if !meta.is_file() || meta.len() > 24 * MB {
            return None;
        }
        let mut text = String::new();
        doc.take(24 * MB + 1).read_to_string(&mut text).ok()?;
        if text.len() as u64 > 24 * MB {
            return None;
        }
        let mut names = BTreeSet::new();
        references(
            &serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?,
            &mut names,
        );
        let mut budget = 32 * MB;
        let mut result = vec![];
        for url in names {
            let rel = url.strip_prefix("./").unwrap_or(&url);
            let (folder, file) = rel.split_once('/')?;
            let Some(f) = child(&parent, folder, true).and_then(|dir| child(&dir, file, false))
            else {
                continue;
            };
            let Ok(meta) = f.metadata() else { continue };
            let image = folder == "images";
            let limit = budget.min(if image { 15 * MB } else { MB });
            if !meta.is_file() || meta.len() > limit {
                continue;
            }
            let mut bytes = Vec::new();
            if f.take(limit + 1).read_to_end(&mut bytes).is_err() || bytes.len() as u64 > limit {
                continue;
            }
            budget -= bytes.len() as u64;
            let data = if image {
                base64::engine::general_purpose::STANDARD.encode(bytes)
            } else if let Ok(text) = String::from_utf8(bytes) {
                text
            } else {
                continue;
            };
            result.push((url, data));
        }
        Some((text, result))
    }
}
