//! Publish whole workspace snapshots. A failed write never truncates the last valid file.
use super::*;
use std::{fs, io::Write, path::Path, time::Duration};

fn previous(path: &Path) -> PathBuf {
    path.with_extension("previous.json")
}
// Never replay requests on startup. Partial text is informational and cannot carry edit actions.
pub fn finish_interrupted(data: &mut Workspace) -> bool {
    let mut changed = false;
    for chat in &mut data.chats {
        if chat.messages.last().is_some_and(|m| m.0) {
            let mut text = std::mem::take(&mut chat.partial);
            if !text.is_empty() {
                text.push_str("\n\n")
            }
            text.push_str("Response interrupted. Reuse the last prompt to try again.");
            chat.messages.push((false, text, None));
            changed = true;
        }
    }
    changed
}
pub fn open(path: &Path) -> (Workspace, bool, Option<String>) {
    let bytes = match fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return (
                Workspace::default(),
                false,
                Some(format!("Cannot open workspace. Saving paused · {e}")),
            );
        }
    };
    if let Some(ref bytes) = bytes {
        if let Ok(data) = serde_json::from_slice::<Workspace>(bytes) {
            return (data, true, None);
        }
        let damaged = path.with_extension(format!("invalid-{}.json", next_id()));
        if let Err(e) = fs::rename(path, &damaged) {
            return (
                Workspace::default(),
                false,
                Some(format!(
                    "Saving paused. Cannot preserve the damaged file · {e}"
                )),
            );
        }
    }
    if let Ok(data) = fs::read(previous(path))
        && let Ok(workspace) = serde_json::from_slice(&data)
    {
        let restored = store(path, &workspace).is_ok();
        return (
            workspace,
            restored,
            Some(if restored {
                "Recovered your previous workspace and drafts.".into()
            } else {
                "Recovered your previous workspace. Saving paused.".into()
            }),
        );
    }
    (
        Workspace::default(),
        true,
        if bytes.is_some() {
            Some(
                "Kept the damaged workspace in a separate file. No previous snapshot available."
                    .into(),
            )
        } else {
            None
        },
    )
}
fn publish(path: &Path, data: &[u8]) -> anyhow::Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    f.write_all(data)?;
    f.as_file().sync_all()?;
    f.persist(path)?;
    Ok(())
}
pub fn store(path: &Path, w: &Workspace) -> anyhow::Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    let bytes = serde_json::to_vec(w)?;
    match fs::read(path) {
        Ok(old) if old == bytes => return Ok(()),
        Ok(old) => publish(&previous(path), &old)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    publish(path, &bytes)
}
impl Studio {
    pub fn start_autosave(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut last = (0u64, 0u64, 0usize);
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                if this
                    .update(cx, |s, cx| {
                        let partial_bytes =
                            s.data.chats.iter().map(|c| c.partial.len()).sum::<usize>();
                        let c = &mut s.data.chats[s.data.active];
                        let draft = s.input.read(cx).value();
                        let at = (c.id, c.time.to_bits(), partial_bytes);
                        if draft != c.draft || last != at {
                            c.draft = draft;
                            last = at;
                            s.save()
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach()
    }
}
#[cfg(test)]
mod tests {
    use super::{Workspace, fs, open, previous, store};
    #[test]
    fn interrupted_chat_preserves_text_once_and_does_not_resubmit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        let mut w = Workspace::default();
        w.chats[0]
            .messages
            .push((true, "Zeige die Szenen".into(), None));
        w.chats[0].busy = true;
        w.chats[0].partial = "Drei Szenen".into();
        store(&path, &w).unwrap();
        let (mut data, _, _) = open(&path);
        assert!(super::finish_interrupted(&mut data));
        assert!(!super::finish_interrupted(&mut data));
        let c = &data.chats[0];
        assert!(!c.busy && c.partial.is_empty() && c.plans.is_empty());
        assert!(c.messages[1].1.starts_with("Drei Szenen"));
        assert_eq!(c.messages.len(), 2);
    }
    #[test]
    fn interrupted_writes_recover_valid_drafts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        let mut w = Workspace::default();
        w.chats[0].draft = "Untertitel überarbeiten".into();
        w.projects[0].brief = "Quiet".into();
        store(&path, &w).unwrap();
        w.chats[0].time = 2.;
        store(&path, &w).unwrap();
        let snapshot = fs::read(previous(&path)).unwrap();
        store(&path, &w).unwrap();
        assert_eq!(snapshot, fs::read(previous(&path)).unwrap());
        fs::write(&path, b"{").unwrap();
        let (result, ok, warning) = open(&path);
        assert!(ok && warning.is_some());
        assert_eq!(result.chats[0].draft, w.chats[0].draft);
        assert_eq!(result.projects[0].brief, "Quiet");
        assert!(open(&path).2.is_none());
    }
}
