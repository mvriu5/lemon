![Lemon — A native video editor for Windows](docs/images/lemon.svg)

# Lemon

Lemon is a native Windows video editor built with Rust and GPUI. Cut footage on the timeline, edit a transcript, or describe a change in chat. Preview each proposed edit and choose which steps to keep.

[Build on Windows](#build-on-windows) · [First cut](#make-your-first-cut) · [Models](#choose-a-model) · [Shortcuts](#keyboard-shortcuts) · [Privacy](#what-lemon-shares)

## Build on Windows

Install the Rust MSVC toolchain, Visual Studio C++ Build Tools, and the Windows SDK. From the repository root, run these commands in PowerShell.

```powershell
cargo build --release --locked
.\target\release\lemon.exe
```

If you already have a packaged copy, open `dist\Lemon.exe`. Standard playback and MP4 export use Windows Media Foundation and Windows.Media.Editing. They work without FFmpeg or a local web server.

## Make your first cut

1. Click the folder beside **Projects** to create a project. Each project has a shared **Library**. Each chat has its own cut.
2. Drop videos into the window or press **Ctrl+O**. Drag another clip onto the timeline to append it, or onto the preview to add a picture-in-picture layer at the playhead.
3. Drag across the timeline, then right-click the selection to keep or remove it. Use the scissors to split a clip at the playhead. Drag the pieces to reorder them.
4. Click **Export** to save the selected range as an MP4. Clear the selection with the **×** beside its duration to export the whole cut. Choose a new filename to keep existing exports intact.

### Try a local edit

Select **Local tools**, import a video at least five seconds long, and enter this request.

> Keep the first 4 seconds, split at 2 seconds, and set the title to “Morning Light”.

Open **Review** under the reply. Switch between **Before** and **After**, play the preview, and turn individual steps on or off. Each step uses the timeline left by the previous step. **Apply selected** saves the previous cut in version history. **Cancel** discards the preview.

Local tools understand simple English and German requests. Try `Seek to 0:03`, `Animated text 1 to 3 slide "Hello"`, or `Use @1 and append @2`. Removing pauses and generating captions require local analysis and usable audio.

## Choose a model

| Provider | Setup |
| --- | --- |
| Local tools | Works offline without an account. |
| Codex or Claude Code | Sign in with the installed CLI, then open **Settings → AI** and choose **Check and enable**. |
| Ollama or an OpenAI-compatible endpoint | Open **Settings → API & local** and enter the endpoint and model. API keys stay in memory for the current session. |

Lemon remembers the selected model separately for Codex and Claude Code across restarts. New chats use the default provider and its saved model. Chats with an explicit selection keep their own choice. Use **Make default** to change the provider for new chats.

The picker reads model names and supported reasoning levels from the local CLI. Claude aliases show the version reported by Claude Code. If the list looks outdated, refresh usage in the provider settings. Available models depend on your CLI and account.

### Work across chats

- **Steer** or **Enter** during a response stops the request and retries it with your correction. This can incur additional provider usage.
- **Queue** holds up to eight follow-ups per chat. Each starts after the previous reply succeeds, even if you switch chats. **Clear** empties the queue. Stopping the response, an error, or quitting Lemon discards pending requests.
- **@ → Edit several videos** sends the next prompt, references, and selected styles to up to eight chats in one project. Each chat makes a separate request to the selected provider with its own history and timeline. Review each proposal independently.
- Right-click a chat and choose **New variation** to copy the cut into a fresh conversation using the same source files. **Next episode** starts an empty timeline with the previous look, style names, and an editable target duration when known.
- **Activity** lists running requests, analysis, proxy generation, and exports. You can cancel jobs or jump to a running chat. Right-click a message to copy or reuse it.

## Find footage and reuse a style

Type **@** or click it under the prompt to see project videos and files. Keep typing to filter the list. Click a result or use the arrow keys and Tab. **Import media** opens the file picker. Library search also matches tags and recognized speech. Right-click a clip and choose **Analysis & proxy** for scene changes, speech, pauses, and suggested highlights. These are estimates.

Use **@ → Add reference** to attach a JPEG, PNG, or video as a visual example. Click its card to explain what to borrow or set the middle sample time. References stay linked to their source files and are excluded from the timeline.

Open **Styles** in the sidebar to save instructions and examples. Start from the current cut, bookmark a reply, or write your own instructions. Type **#** to combine up to six styles in a prompt. With a vision-capable model and a saved style called `#product`, try this request.

> Use @1 with #product. Show “€29” in the lower left from 1 to 3 seconds. Slowly zoom the first clip to 120%.

## Edit the timeline

Open **Edit timeline** to work with the larger preview and Inspector.

- **Trim and rearrange.** Drag clip edges to shorten a clip. Ctrl-click or Shift-click to select several main-track clips. The main track stays contiguous. Hold Alt to temporarily bypass snapping.
- **Add layers.** Use **Text**, **Shape**, **Image**, **Music**, or **Video layer** at the playhead. Picture-in-picture starts muted in the upper right. Images and music added in the Inspector stay linked to their original files.
- **Position and animate.** Use **On canvas** to move or resize a layer. The outline follows your pointer and the preview updates on release. Enter a precise value and press Enter to apply it or Esc to cancel. Set **Zoom at playhead** at several times to interpolate between zoom levels. Graphics support fade, slide, and bounce entrances.
- **Adjust the look and sound.** Depending on the layer, adjust speed, volume, fades, rotation, masks, brightness, contrast, and saturation. **Style & transitions** saves font, color, and transition presets across projects. **Opening title** adds an animated introduction.

### Captions, transcripts, and notes

**Captions** generates subtitles locally, imports SRT or WebVTT, and exports SRT. Drag a caption to change its timing. Double-click to fix spelling or clear the text and save to remove it.

**Captions → Edit video by transcript** removes the corresponding video and audio. Select whole lines or click a sentence to delete individual words. When only sentence timestamps exist, Lemon estimates word boundaries by splitting the duration evenly. Preview the result before applying.

Speech recognition uses the installed Windows language. To use whisper.cpp, set `LEMON_WHISPER_CLI` and `LEMON_WHISPER_MODEL` to absolute paths.

**Timeline notes** attaches comments to moments or ranges. Click a timestamp to jump there or click the note to insert it into a draft. **Version history** stores named snapshots per chat. Undo and redo last for the current session.

## Keyboard shortcuts

| Action | Shortcut |
| --- | --- |
| New chat | Ctrl+N |
| Import videos | Ctrl+O |
| Toggle Library | Ctrl+L |
| Search chat | Ctrl+F |
| Undo / redo outside text fields | Ctrl+Z / Ctrl+Y |
| Play or pause outside text fields | Space |
| Export MP4 | Ctrl+E |
| Toggle Inspector | Ctrl+Shift+E |
| Split / select all main clips in the Inspector | Ctrl+B / Ctrl+A |
| Step 1/30 second in the Inspector | Left / Right |
| Step one second in the Inspector | Shift+Left / Shift+Right |
| Settings | Ctrl+, |
| Dismiss a dialog | Esc |

Drag a divider to resize the panes. Double-click it to reset the width. **Settings → Appearance** includes a reduced-motion option.

## What Lemon shares

The selected provider receives recent messages and active clip details such as filename, duration, and playhead position. Right-click a project and open **Project memory** to edit the brief or forget decisions.

**Remember edits and include project context** adds the project name, brief, accepted edits, library filenames, source ranges, analysis summaries, and a summary of manual changes. Turn it off to omit this extra context for external providers. Explicit clip mentions, references, and styles still travel with the request.

A prompt can include up to five references, including style assets. A vision model receives reference names, notes, approximate palettes, one preview per image, and three stills per video at 10%, the chosen time, and 90%. Lemon estimates shot changes from up to 48 visual samples. Short cuts can be missed. Reference audio is excluded. Right-click the prompt to attach three stills from the current cut or insert a transcript or note for review before sending.

## Local files and recovery

Lemon keeps its data under `%LOCALAPPDATA%\Lemon`.

| Location | Contents |
| --- | --- |
| `workspace.json` | Projects, chats, edit history, model choices, and settings |
| `workspace.previous.json` | Previous workspace snapshot used for recovery |
| `media\` | Project copies of imported files |
| `cache\` | Analysis, transcripts, and preview proxies |

Lemon checks drafts, playback positions, and running replies every two seconds. If the workspace is damaged, it preserves that file and tries the previous snapshot. Interrupted requests require manual resubmission.

Removing library entries leaves originals, import copies, and cached analyses on disk. **Settings → Storage** shows logical sizes and lets you clear recognized cache files after confirmation. Shared files may count twice. Back up the whole Lemon folder along with any linked media.

## Playback and export

Lemon uses Direct3D 11 when available and falls back to software decoding. Opening a video with an edge longer than 1440 pixels can generate a smaller preview proxy. Exports use the original sources and follow the first clip's dimensions and frame rate where supported by installed Windows codecs.

Complex effects run on the CPU. Mixing audio uses temporary disk space, and speed changes can alter pitch. You can run several exports with distinct filenames. Keep Lemon open until they finish. Each export uses the cut captured at the start and flags subsequent changes. Lemon verifies dimensions, duration within half a second, frame decoding, and the expected audio track. Cancelling the Afterglow demo export takes effect after its temporary source video is ready.

## Development

```powershell
cargo fmt --check
cargo test --locked
cargo build --release --locked --target-dir target/optimized
```

The last command writes `target\optimized\release\lemon.exe`. To rebuild the Windows icon from the original artwork, run `.\tools\icon.ps1` before building.

Optional media tests use `LEMON_TEST_VIDEO` for a moving MP4 with audio at least three seconds long and `LEMON_TEST_WAV` for a local speech recording. Live CLI tests require signed-in providers. Debug builds accept `LEMON_TEST_WORKSPACE` for an isolated workspace JSON file.
