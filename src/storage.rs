use super::*;
use crate::ui::*;
use std::{fs, os::windows::fs::MetadataExt, path::Path};

#[derive(Default)]
pub struct State {
    busy: bool,
    confirm: bool,
    report: Option<Report>,
}
#[derive(Default)]
struct Report {
    bytes: [u64; 3],
    count: [usize; 3],
    unused: u64,
    unused_count: usize,
    removed: usize,
    failed: usize,
}
fn ordinary(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_attributes() & 0x400 == 0)
}
fn entries(dir: &Path) -> Vec<PathBuf> {
    if !ordinary(dir) {
        return vec![];
    }
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|v| v.path())
        .filter(|p| ordinary(p))
        .collect()
}
fn scan(root: &Path, saved: &str, clear: bool) -> Report {
    // Project files may use either Windows separator, including mixed paths.
    // Resolve aliases before touching even a generated file.
    fn gather(v: &serde_json::Value, out: &mut std::collections::HashSet<String>) {
        match v {
            serde_json::Value::String(s) if Path::new(s).is_absolute() => {
                out.insert(normalize(Path::new(s)));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|v| gather(v, out)),
            serde_json::Value::Object(m) => m.values().for_each(|v| gather(v, out)),
            _ => {}
        }
    }
    fn normalize(p: &Path) -> String {
        p.canonicalize()
            .unwrap_or_else(|_| p.to_owned())
            .to_string_lossy()
            .replace('/', "\\")
            .to_lowercase()
    }
    let mut protected = std::collections::HashSet::new();
    let Ok(tree) = serde_json::from_str(saved) else {
        return Report {
            failed: 1,
            ..Default::default()
        };
    };
    gather(&tree, &mut protected);
    let mut r = Report::default();
    for folder in entries(&root.join("media")) {
        for p in entries(&folder) {
            if !p.is_file() {
                continue;
            }
            let size = p.metadata().map_or(0, |m| m.len());
            r.bytes[0] += size;
            r.count[0] += 1;
            let key = normalize(&p);
            if !protected.contains(&key) {
                r.unused += size;
                r.unused_count += 1;
            }
        }
    }
    let cache = root.join("cache");
    if !ordinary(&cache) {
        return r;
    }
    for (i, folder, pattern) in [
        (1, "proxies", r"^[a-f0-9]{16}\.(mp4|json)$"),
        (
            2,
            "analysis",
            r"^(import-[0-9a-f]{16}|[a-f0-9]{16}-[0-9]+)\.json$",
        ),
    ] {
        let re = regex::Regex::new(pattern).unwrap();
        for p in entries(&cache.join(folder)) {
            if !p.is_file() || !re.is_match(&p.file_name().unwrap_or_default().to_string_lossy()) {
                continue;
            }
            if clear && !protected.contains(&normalize(&p)) {
                match fs::remove_file(&p) {
                    Ok(()) => {
                        r.removed += 1;
                        continue;
                    }
                    Err(_) => r.failed += 1,
                }
            }
            r.bytes[i] += p.metadata().map_or(0, |m| m.len());
            r.count[i] += 1;
        }
    }
    r
}
fn size(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.2} GB", n as f64 / 1073741824.)
    } else {
        format!("{:.1} MB", n as f64 / 1048576.)
    }
}
impl Studio {
    pub fn scan_storage(&mut self, clear: bool, cx: &mut Context<Self>) {
        if self.flow.storage.busy {
            return;
        }
        if clear
            && (self.desk.working()
                || self.data.chats.iter().any(|v| v.busy)
                || self.library_pending() > 0)
        {
            self.notice("Wait for background jobs to finish.", cx);
            return;
        }
        self.flow.storage.busy = true;
        self.flow.storage.confirm = false;
        let root = file().parent().unwrap().to_owned();
        let saved = serde_json::to_string(&self.data).unwrap_or_default();
        let task = cx
            .background_executor()
            .spawn(async move { scan(&root, &saved, clear) });
        cx.spawn(async move |this, cx| {
            let report = task.await;
            let _ = this.update(cx, |s, cx| {
                s.flow.storage.busy = false;
                s.flow.storage.report = Some(report);
                if clear {
                    s.desk.reports.clear();
                    s.desk.proxies.clear();
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }
    pub fn storage_body(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.flow.storage;
        let mut body = col().gap_3().child(
            row()
                .justify_between()
                .child(bold().child("Local storage"))
                .child(
                    button("refresh-storage")
                        .child("Refresh")
                        .on_click(cx.listener(|s, _, _, cx| s.scan_storage(false, cx))),
                ),
        );
        if state.busy {
            return body.child(muted().child("Reading local storage…"));
        }
        let Some(r) = &state.report else { return body };
        body = body
            .child(div().text_size(px(26.)).child(size(r.bytes.iter().sum())))
            .child(muted().child("Logical file sizes · Shared files may count twice."));
        for (i, title) in [
            "Imported media",
            "Preview proxies",
            "Analysis & transcripts",
        ]
        .iter()
        .enumerate()
        {
            body = body.child(
                row()
                    .p_3()
                    .rounded_lg()
                    .bg(rgb(PAPER))
                    .justify_between()
                    .child(*title)
                    .child(muted().child(format!("{} files · {}", r.count[i], size(r.bytes[i])))),
            )
        }
        body=body.child(muted().child(format!("{} imports ({}) have no reference in the saved project data. Older backups may still use them. Imports and originals are always kept.",r.unused_count,size(r.unused))))
            .child(muted().child("Clearing cache removes local analysis including transcripts and proxy files. Saved captions and edits remain. Reopen a project to rebuild its cache."));
        if r.removed + r.failed > 0 {
            body = body.child(muted().child(format!(
                "Removed {} files · {} in use or unavailable",
                r.removed, r.failed
            )))
        }
        body.child(
            row()
                .gap_2()
                .child(
                    button("clear-storage")
                        .px_3()
                        .bg(rgb(PAPER))
                        .child(if state.confirm {
                            "Confirm cache deletion"
                        } else {
                            "Clear cache"
                        })
                        .on_click(cx.listener(|s, _, _, cx| {
                            if s.flow.storage.confirm {
                                s.scan_storage(true, cx)
                            } else {
                                s.flow.storage.confirm = true;
                                cx.notify()
                            }
                        })),
                )
                .when(state.confirm, |v| {
                    v.child(
                        button("cancel-storage")
                            .child("Cancel")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.flow.storage.confirm = false;
                                cx.notify()
                            })),
                    )
                }),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn cache_cleanup_preserves_imports_unknown_and_referenced_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let paths = [
            "media/32/video.mp4",
            "cache/proxies/other.mp4",
            "cache/proxies/0123456789abcdef.mp4",
            "cache/analysis/import-123456789abcdef0.json",
        ];
        for name in paths {
            let p = root.join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"x").unwrap();
        }
        let r = scan(
            root,
            &serde_json::to_string(&root.join(paths[2]))
                .unwrap()
                .to_lowercase(),
            true,
        );
        assert_eq!(r.removed, 1);
        assert!(paths[..3].iter().all(|p| root.join(p).is_file()));
        assert!(!root.join(paths[3]).exists());
    }
}
