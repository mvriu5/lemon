use super::*;
use crate::ui::{INK, LINE, MUTED, WHITE, base_button, bold, button, col, icon, muted, row};

use std::time::Duration;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Project {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub library: Vec<crate::library::Clip>,
    #[serde(default)]
    pub files: Vec<crate::library::ProjectFile>,
    #[serde(default)]
    pub brief: String,
    #[serde(default)]
    pub decisions: Vec<String>,
    #[serde(default)]
    pub private: bool,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) collapsed: bool,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            id: 0,
            library: Vec::new(),
            files: vec![],
            brief: String::new(),
            decisions: vec![],
            private: false,
            name: "My project".into(),
            collapsed: false,
        }
    }
}

impl Workspace {
    pub(crate) fn migrate_projects(&mut self) -> bool {
        let mut changed = false;
        if self.projects.is_empty() {
            self.projects.push(Project::default());
            changed = true;
        }
        if self.chats.is_empty() {
            self.add_chat(0);
            changed = true;
        }
        if self.active >= self.chats.len() {
            self.active = 0;
            changed = true;
        }
        let mut ids = std::collections::HashSet::new();
        for chat in &mut self.chats {
            if chat.id == 0 || !ids.insert(chat.id) {
                chat.id = next_id();
                ids.insert(chat.id);
                changed = true;
            }
            if chat.project >= self.projects.len() {
                chat.project = 0;
                changed = true;
            }
        }
        changed
    }

    fn add_chat(&mut self, project: usize) -> usize {
        self.chats.push(Chat {
            id: crate::next_id(),
            project,
            name: "New chat".into(),
            ..Default::default()
        });
        self.chats.len() - 1
    }

    fn move_chat(&mut self, chat: usize, project: usize) {
        let source = &self.chats[chat];
        let paths = source
            .path
            .iter()
            .chain(source.edit.parts.iter().map(|part| &part.path))
            .chain(source.edit.overlays.iter().map(|part| &part.path));
        let originals = &self.projects[source.project].library;
        let clips: Vec<_> = paths
            .filter_map(|path| originals.iter().find(|c| &c.path == path).cloned())
            .collect();
        let target = &mut self.projects[project].library;
        for clip in clips {
            if !target.iter().any(|c| c.path == clip.path) {
                target.push(clip);
            }
        }
        self.chats[chat].project = project;
        self.projects[project].collapsed = false;
    }

    fn add_project(&mut self, name: String) -> usize {
        self.projects.push(Project {
            id: crate::next_id(),
            name,
            ..Default::default()
        });
        self.projects.len() - 1
    }

    fn node_name(&self, node: Node) -> &str {
        match node {
            Node::Project(p) => &self.projects[p].name,
            Node::Chat(i) => &self.chats[i].name,
        }
    }

    fn duplicate(&mut self, node: Node) -> usize {
        let copy = |chat: &Chat, project: usize| Chat {
            id: crate::next_id(),
            project,
            busy: false,
            partial: String::new(),
            phase: String::new(),
            draft: String::new(),
            ..chat.clone()
        };
        match node {
            Node::Chat(i) => {
                let source = &self.chats[i];
                let mut clone = copy(source, source.project);
                clone.name = format!("{} copy", source.name);
                self.chats.push(clone);
                self.chats.len() - 1
            }
            Node::Project(p) => {
                let project = self.add_project(format!("{} copy", self.projects[p].name));
                self.projects[project].library = self.projects[p].library.clone();
                self.projects[project].files = self.projects[p].files.clone();
                self.projects[project].brief = self.projects[p].brief.clone();
                self.projects[project].decisions = self.projects[p].decisions.clone();
                self.projects[project].private = self.projects[p].private;
                let mut active = None;
                let start = self.chats.len();
                for i in 0..start {
                    if self.chats[i].project == p {
                        if i == self.active {
                            active = Some(self.chats.len())
                        }
                        let mut clone = copy(&self.chats[i], project);
                        for plan in clone.plans.values_mut() {
                            if plan.project == self.projects[p].id {
                                plan.project = self.projects[project].id;
                            }
                        }
                        self.chats.push(clone);
                    }
                }
                if self.chats.len() == start {
                    self.add_chat(project)
                } else {
                    active.unwrap_or(self.chats.len() - 1)
                }
            }
        }
    }

    // Only workspace metadata is removed. Preserve a surviving active chat
    // even when a preceding chat or project shifts its position.
    fn remove_node(&mut self, node: Node) -> bool {
        let active = self.active;
        let project = self.chats[active].project;
        let replaced = match node {
            Node::Chat(i) => {
                self.chats.remove(i);
                if i < active {
                    self.active -= 1;
                }
                i == active
            }
            Node::Project(p) => {
                self.projects.remove(p);
                self.active -= self.chats[..active]
                    .iter()
                    .filter(|c| c.project == p)
                    .count();
                self.chats.retain(|c| c.project != p);
                for chat in &mut self.chats {
                    if chat.project > p {
                        chat.project -= 1;
                    }
                }
                if self.projects.is_empty() {
                    self.add_project("My project".into());
                }
                project == p
            }
        };
        if replaced {
            let target = project.min(self.projects.len() - 1);
            self.active = self
                .chats
                .iter()
                .rposition(|c| c.project == target)
                .unwrap_or_else(|| self.add_chat(target));
            self.projects[target].collapsed = false;
        }
        replaced
    }
    fn rows(&self) -> Vec<Node> {
        let mut groups = vec![Vec::new(); self.projects.len()];
        for (i, chat) in self.chats.iter().enumerate().rev() {
            groups[chat.project].push(Node::Chat(i));
        }
        let mut rows = Vec::with_capacity(self.projects.len() + self.chats.len());
        for (i, group) in groups.into_iter().enumerate().rev() {
            rows.push(Node::Project(i));
            if !self.projects[i].collapsed {
                rows.extend(group);
            }
        }
        rows
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Node {
    Project(usize),
    Chat(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Create(Option<usize>),
    Rename(Node),
    Delete(Node),
    Menu(Node),
    Move(usize),
}
pub(crate) struct Tree {
    anchor: Point<Pixels>,
    input: Entity<Input>,
    panel: Option<Panel>,
    scroll: ScrollHandle,
}

impl Tree {
    pub(crate) fn new(cx: &mut Context<Studio>) -> Self {
        let input = cx.new(|cx| Input::new("Name", cx).single_line());
        cx.observe(&input, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&input, |s, _, _: &input::Submit, cx| s.finish_name(cx))
            .detach();
        Self {
            anchor: Default::default(),
            input,
            panel: None,
            scroll: ScrollHandle::new(),
        }
    }
}

struct Hint(&'static str);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(INK))
            .text_color(rgb(WHITE))
            .text_size(px(12.))
            .child(self.0)
    }
}

fn small(id: impl Into<ElementId>, glyph: &'static str, title: &'static str) -> Stateful<Div> {
    button(id)
        .size(px(23.))
        .px_0()
        .rounded_md()
        .tooltip(move |_, cx| cx.new(|_| Hint(title)).into())
        .child(icon(glyph, 14., MUTED))
}

impl Studio {
    pub(crate) fn fresh_in(&mut self, project: usize, cx: &mut Context<Self>) {
        let i = self.data.add_chat(project);
        self.switch(i, cx);
    }

    pub(crate) fn reveal_chat(&mut self) {
        self.creative.panel = None;
        self.project_tree.panel = None;
        let project = self.chat().project;
        let target = if self.data.projects[project].collapsed {
            Node::Project(project)
        } else {
            Node::Chat(self.data.active)
        };
        if let Some(i) = self.data.rows().iter().position(|node| *node == target) {
            self.project_tree.scroll.scroll_to_item(i);
        }
    }

    pub(crate) fn project_overlay_open(&self) -> bool {
        self.creative.panel.is_some() || self.project_tree.panel.is_some()
    }

    pub(crate) fn close_project_overlay(&mut self, cx: &mut Context<Self>) -> bool {
        if self.creative.panel.take().is_some() {
            let composer = self.input.focus_handle(cx);
            let studio = cx.entity_id();
            cx.defer(move |cx| {
                cx.with_window(studio, |window, cx| composer.focus(window, cx));
            });
            cx.notify();
            return true;
        }
        let Some(panel) = self.project_tree.panel.take() else {
            return false;
        };
        if matches!(panel, Panel::Create(_) | Panel::Rename(_)) {
            let studio = cx.entity_id();
            let field = self.project_tree.input.focus_handle(cx);
            let composer = self.input.focus_handle(cx);
            // A name submission can also originate from the IME without a
            // Window argument. Restore focus once the modal has closed.
            cx.defer(move |cx| {
                cx.with_window(studio, |window, cx| {
                    if field.is_focused(window) {
                        composer.focus(window, cx);
                    }
                });
            });
        }
        cx.notify();
        true
    }

    fn project_menu_at(
        &mut self,
        node: Node,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.project_tree.panel = Some(Panel::Menu(node));
        self.project_tree.anchor = position;
        self.panel.focus.focus(window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    fn start_name(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        let value = match panel {
            Panel::Create(_) => String::new(),
            Panel::Rename(node) => self.data.node_name(node).to_owned(),
            _ => return,
        };
        self.project_tree.panel = Some(panel);
        let input = &self.project_tree.input;
        input.update(cx, |v, cx| v.set_value(value, cx));
        input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn finish_name(&mut self, cx: &mut Context<Self>) {
        let name = self.project_tree.input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            return;
        }
        match self.project_tree.panel {
            Some(Panel::Create(moving)) => {
                self.close_project_overlay(cx);
                let project = self.data.add_project(name);
                if let Some(i) = moving {
                    self.transfer_chat(i, project, cx);
                } else {
                    self.fresh_in(project, cx);
                }
                return;
            }
            Some(Panel::Rename(Node::Chat(i))) => self.data.chats[i].name = name,
            Some(Panel::Rename(Node::Project(i))) => self.data.projects[i].name = name,
            _ => return,
        }
        self.close_project_overlay(cx);
        self.save();
    }

    fn transfer_chat(&mut self, index: usize, project: usize, cx: &mut Context<Self>) {
        if self.data.active == index {
            self.reset_library(cx)
        }
        self.data.move_chat(index, project);
        self.reveal_chat();
        self.save();
        cx.notify();
    }

    fn confirm_delete(&mut self, node: Node, cx: &mut Context<Self>) {
        if let Node::Project(i) = node
            && self.library.page == Some(self.data.projects[i].id)
        {
            self.close_library_page(cx)
        }
        if self.data.remove_node(node) {
            self.reset_library(cx);
            // switch() stores the visible editor text into the active draft.
            // Replace the deleted chat's editor content before that happens.
            let draft = self.chat().draft.clone();
            self.input.update(cx, |v, cx| v.set_value(draft, cx));
            self.switch(self.data.active, cx);
        } else {
            self.reveal_chat();
            self.save();
            cx.notify();
        }
    }

    fn project_menu(&self, node: Node, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let anchor = self.project_tree.anchor;
        let x = f32::from(anchor.x).clamp(8., (width - 226.).max(8.));
        let y = (f32::from(anchor.y) + 4.).clamp(8., (height - 285.).max(8.));
        let item = |id: &'static str, glyph, label: &'static str| {
            button(id)
                .h(px(34.))
                .gap_2()
                .px_3()
                .justify_start()
                .rounded_md()
                .child(icon(glyph, 15., MUTED))
                .child(label)
        };
        let mut menu = col()
            .absolute()
            .left(px(x))
            .top(px(y))
            .occlude()
            .w(px(218.))
            .p_1()
            .bg(rgb(WHITE))
            .border_1()
            .border_color(rgb(LINE))
            .text_size(px(13.))
            .shadow_lg()
            .rounded_xl()
            .child(
                muted()
                    .px_3()
                    .py_2()
                    .truncate()
                    .child(self.data.node_name(node).to_owned()),
            );
        menu = menu.child(match node {
            Node::Project(p) => item("node-new-chat", "plus", "New chat").on_click(cx.listener(
                move |s, _, w, cx| {
                    s.fresh_in(p, cx);
                    s.input.focus_handle(cx).focus(w, cx);
                },
            )),
            Node::Chat(i) => item("node-move", "folder-input", "Move to project…").on_click(
                cx.listener(move |s, _, _, cx| {
                    s.project_tree.panel = Some(Panel::Move(i));
                    cx.notify();
                }),
            ),
        });
        if let Node::Chat(i) = node {
            menu = menu
                .child(
                    item("node-variation", "layers", "New variation")
                        .on_click(cx.listener(move |s, _, _, cx| s.fork_cut(i, false, cx))),
                )
                .child(
                    item("node-episode", "clapperboard", "Next episode")
                        .on_click(cx.listener(move |s, _, _, cx| s.fork_cut(i, true, cx))),
                );
        }
        if let Node::Project(p) = node {
            menu = menu.child(
                item("node-library", "library", "Open library")
                    .on_click(cx.listener(move |s, _, w, cx| s.show_library_page(p, w, cx))),
            );
            menu = menu.child(
                item("node-memory", "notebook-pen", "Project memory…").on_click(cx.listener(
                    move |s, _, w, cx| {
                        s.close_project_overlay(cx);
                        s.open_brief(p, w, cx)
                    },
                )),
            )
        }
        menu.child(
            item("node-rename", "pencil", "Rename…")
                .on_click(cx.listener(move |s, _, w, cx| s.start_name(Panel::Rename(node), w, cx))),
        )
        .child(
            item("node-copy", "copy", "Duplicate").on_click(cx.listener(move |s, _, _, cx| {
                let i = s.data.duplicate(node);
                s.switch(i, cx);
            })),
        )
        .child(div().mx_2().my_1().h(px(1.)).bg(rgb(LINE)))
        .child(
            base_button("node-delete")
                .justify_start()
                .px_3()
                .rounded_md()
                .text_color(rgb(0xc12b32))
                .hover(|d| d.bg(rgb(0xffefef)))
                .child(icon("trash-2", 15., 0xc12b32))
                .child("Delete…")
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.project_tree.panel = Some(Panel::Delete(node));
                    cx.notify();
                })),
        )
    }

    fn project_dialog(&self, panel: Panel, cx: &mut Context<Self>) -> Div {
        let (glyph, title, primary) = match panel {
            Panel::Create(None) => ("folder-plus", "New project", "Create project"),
            Panel::Create(Some(_)) => ("folder-plus", "New project", "Create and move"),
            Panel::Rename(Node::Project(_)) => ("pencil", "Rename project", "Save changes"),
            Panel::Rename(Node::Chat(_)) => ("pencil", "Rename chat", "Save changes"),
            Panel::Delete(Node::Project(_)) => ("trash-2", "Delete project?", "Delete project"),
            Panel::Delete(Node::Chat(_)) => ("trash-2", "Delete chat?", "Delete chat"),
            Panel::Move(_) => ("folder-input", "Move chat", ""),
            Panel::Menu(_) => unreachable!(),
        };
        let danger = matches!(panel, Panel::Delete(_));
        let fill = if danger { 0xc12b32 } else { self.accent_fill() };
        let tint = if danger { 0xffefef } else { self.accent_tint() };
        let ink = if danger {
            0xc12b32
        } else {
            self.accent_label()
        };
        let mut dialog = col()
            .w(px(404.))
            .p_5()
            .gap_4()
            .rounded_2xl()
            .shadow_xl()
            .occlude()
            .bg(rgb(WHITE))
            .border_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .gap_3()
                    .child(
                        row()
                            .justify_center()
                            .size(px(34.))
                            .rounded_lg()
                            .bg(rgb(tint))
                            .child(icon(glyph, 18., ink)),
                    )
                    .child(bold().flex_1().text_size(px(17.)).child(title))
                    .child(
                        small("close-project-dialog", "x", "Close").on_click(cx.listener(
                            |s, _, _, cx| {
                                s.close_project_overlay(cx);
                            },
                        )),
                    ),
            );
        match panel {
            Panel::Move(i) => {
                let current = self.data.chats[i].project;
                return dialog
                    .child(muted().truncate().child(self.data.chats[i].name.clone()))
                    .child(
                        col()
                            .id("move-destinations")
                            .max_h(px(220.))
                            .overflow_y_scroll()
                            .children(self.data.projects.iter().enumerate().rev().map(
                                |(p, project)| {
                                    button(("move-to", p))
                                        .justify_start()
                                        .h(px(38.))
                                        .child(icon("folder", 16., MUTED))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .child(project.name.clone()),
                                        )
                                        .when_else(
                                            current == p,
                                            |d| d.cursor_default().child(muted().child("Current")),
                                            |d| {
                                                d.on_click(cx.listener(move |s, _, _, cx| {
                                                    s.transfer_chat(i, p, cx)
                                                }))
                                            },
                                        )
                                },
                            )),
                    )
                    .child(
                        button("move-new-project")
                            .justify_start()
                            .text_color(rgb(ink))
                            .child(icon("folder-plus", 16., ink))
                            .child("New project…")
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.start_name(Panel::Create(Some(i)), w, cx)
                            })),
                    );
            }
            Panel::Delete(node) => {
                let details = match node {
                    Node::Chat(_) => {
                        "This chat and its edit history will be removed. Source files stay on disk."
                            .to_owned()
                    }
                    Node::Project(p) => {
                        let count = self.data.chats.iter().filter(|c| c.project == p).count();
                        let chats = if count == 1 {
                            "1 chat".to_owned()
                        } else {
                            format!("{count} chats")
                        };
                        format!(
                            "This removes the project, {chats} and its library. Source files stay on disk."
                        )
                    }
                };
                dialog = dialog.child(
                    col()
                        .gap_2()
                        .child(
                            bold()
                                .truncate()
                                .child(self.data.node_name(node).to_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(0x585a56))
                                .child(details),
                        ),
                );
            }
            _ => {
                let label = if matches!(panel, Panel::Rename(Node::Chat(_))) {
                    "Chat name"
                } else {
                    "Project name"
                };
                dialog = dialog.child(
                    col().gap_1().child(muted().child(label)).child(
                        row()
                            .h(px(40.))
                            .px_3()
                            .rounded_lg()
                            .border_1()
                            .border_color(rgb(0xb2b4b8))
                            .child(self.project_tree.input.clone()),
                    ),
                );
            }
        }
        let enabled = danger || !self.project_tree.input.read(cx).value().trim().is_empty();
        let text = if danger { WHITE } else { self.accent_text() };
        dialog.child(
            row()
                .gap_2()
                .justify_end()
                .child(
                    button("cancel-project-dialog")
                        .px_3()
                        .child("Cancel")
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.close_project_overlay(cx);
                        })),
                )
                .child(
                    base_button("accept-project-dialog")
                        .px_3()
                        .bg(rgb(fill))
                        .text_color(rgb(text))
                        .font_weight(FontWeight::MEDIUM)
                        .child(primary)
                        .when_else(
                            enabled,
                            |d| {
                                d.hover(|d| d.opacity(0.88)).on_click(cx.listener(
                                    move |s, _, _, cx| match panel {
                                        Panel::Delete(node) => s.confirm_delete(node, cx),
                                        _ => s.finish_name(cx),
                                    },
                                ))
                            },
                            |d| d.cursor_default().opacity(0.45),
                        ),
                ),
        )
    }

    pub(crate) fn project_overlay(
        &self,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, content) = match self.project_tree.panel {
            _ if self.creative.panel.is_some() => {
                ("creative-dialog", self.creative_dialog(height, cx))
            }
            Some(Panel::Menu(node)) => (
                "project-options",
                self.project_menu(node, width, height, cx),
            ),
            Some(panel @ Panel::Move(_)) => ("move-dialog", self.project_dialog(panel, cx)),
            Some(panel) => ("project-dialog", self.project_dialog(panel, cx)),
            None => return div().absolute().into_any_element(),
        };
        let is_menu = matches!(self.project_tree.panel, Some(Panel::Menu(_)));
        let content = if self.motion() {
            content
                .with_animation(
                    id,
                    Animation::new(Duration::from_millis(150)).with_easing(ease_out_quint()),
                    |d, t| d.opacity(0.25 + 0.75 * t).mt(px(7. * (1. - t))),
                )
                .into_any_element()
        } else {
            content.into_any_element()
        };
        row()
            .absolute()
            .inset_0()
            .occlude()
            .justify_center()
            .when(!is_menu, |d| d.bg(rgba(0x12161945)))
            .child(
                div()
                    .id("outside-project-overlay")
                    .absolute()
                    .inset_0()
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.close_project_overlay(cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|s, _, _, cx| {
                            s.close_project_overlay(cx);
                            cx.stop_propagation();
                        }),
                    ),
            )
            .child(content)
            .into_any_element()
    }
    fn project_row(&self, i: usize, w: f32, cx: &mut Context<Self>) -> Div {
        let item = &self.data.projects[i];
        let selected = i == self.library_project();
        let glyph = if item.collapsed {
            "chevron-right"
        } else {
            "chevron-down"
        };
        row()
            .group("project-row")
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    s.project_menu_at(Node::Project(i), e.position, w, cx)
                }),
            )
            .flex_shrink_0()
            .h(px(34.))
            .mt_1()
            .child(
                button(("toggle-project", i))
                    .flex_1()
                    .min_w_0()
                    .justify_start()
                    .gap_1()
                    .px_1()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(if selected { INK } else { 0x61635e }))
                    .child(icon(glyph, 12., MUTED))
                    .when(w >= 196., |d| {
                        d.child(icon(
                            if selected { "folder-open" } else { "folder" },
                            15.,
                            if selected { INK } else { MUTED },
                        ))
                    })
                    .child(div().flex_1().min_w_0().truncate().child(item.name.clone()))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let project = &mut s.data.projects[i];
                        project.collapsed = !project.collapsed;
                        s.project_tree.panel = None;
                        s.save();
                        cx.notify();
                    })),
            )
            .child(
                small(("project-options", i), "ellipsis", "Project options")
                    .when(
                        self.project_tree.panel != Some(Panel::Menu(Node::Project(i))),
                        |d| d.opacity(0.).group_hover("project-row", |d| d.opacity(1.)),
                    )
                    .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                        s.project_menu_at(Node::Project(i), e.position(), w, cx)
                    })),
            )
    }

    fn chat_row(&self, i: usize, w: f32, cx: &mut Context<Self>) -> Div {
        let chat = &self.data.chats[i];
        let active = i == self.data.active && self.library.page.is_none();
        let open = self.project_tree.panel == Some(Panel::Menu(Node::Chat(i)));
        let glyph = if chat.demo || chat.path.is_some() {
            "film"
        } else {
            "message-square"
        };
        col()
            .flex_shrink_0()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    s.project_menu_at(Node::Chat(i), e.position, w, cx)
                }),
            )
            .child(
                row()
                    .group("project-chat")
                    .h(px(34.))
                    .rounded_lg()
                    .pr_1()
                    .when_else(
                        active,
                        |d| d.bg(rgb(self.accent_tint())),
                        |d| d.hover(|d| d.bg(rgb(0xf0f0ef))),
                    )
                    .child(
                        row()
                            .id(("chat", i))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .pl(px(if w >= 196. { 24. } else { 12. }))
                            .gap_2()
                            .cursor_pointer()
                            .text_color(rgb(if active {
                                self.accent_label()
                            } else {
                                0x555752
                            }))
                            .child(icon(
                                glyph,
                                14.,
                                if active { self.accent_label() } else { MUTED },
                            ))
                            .child(div().flex_1().min_w_0().truncate().child(chat.name.clone()))
                            .when(chat.busy, |d| d.child("…"))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if active {
                                    s.project_tree.panel = None;
                                    cx.notify();
                                } else {
                                    s.switch(i, cx);
                                }
                            })),
                    )
                    .child(
                        small(("options", i), "ellipsis", "Chat options")
                            .when(!open, |d| {
                                d.opacity(0.).group_hover("project-chat", |d| d.opacity(1.))
                            })
                            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                                s.project_menu_at(Node::Chat(i), e.position(), w, cx)
                            })),
                    ),
            )
    }
    pub(crate) fn projects(&self, w: f32, cx: &mut Context<Self>) -> impl IntoElement {
        col()
            .mb_2()
            .flex_1()
            .min_h_0()
            .child(
                button("open-recipes")
                    .mb_4()
                    .justify_start()
                    .px_3()
                    .child(icon("palette", 16., MUTED))
                    .child(div().flex_1().truncate().child("Styles"))
                    .child(muted().child(self.data.recipes.len().to_string()))
                    .on_click(cx.listener(|s, _, w, cx| s.open_recipes(w, cx))),
            )
            .child(
                row()
                    .justify_between()
                    .pl_3()
                    .flex_shrink_0()
                    .mb_1()
                    .child(muted().child("Projects"))
                    .child(
                        small("create-project", "folder-plus", "New project").on_click(
                            cx.listener(|s, _, w, cx| s.start_name(Panel::Create(None), w, cx)),
                        ),
                    ),
            )
            .child(
                col()
                    .id("projects")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.project_tree.scroll)
                    .children(self.data.rows().into_iter().map(|node| match node {
                        Node::Project(i) => self.project_row(i, w, cx),
                        Node::Chat(i) => self.chat_row(i, w, cx),
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Node, Project, Workspace};

    #[test]
    fn earlier_workspaces_migrate_without_losing_chat_state() {
        let mut old = serde_json::to_value(Workspace::default()).unwrap();
        old.as_object_mut().unwrap().remove("projects");
        old["chats"][0].as_object_mut().unwrap().remove("project");
        old["chats"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "name": "Intro", "path": "test.mp4", "demo": false,
                "messages": [[true, "Trim it", null]], "time": 1.5, "trim": [1.0, 4.0]
            }));
        old["active"] = 1.into();
        let mut data: Workspace = serde_json::from_value(old).unwrap();
        assert!(data.migrate_projects());
        assert!(!data.migrate_projects());
        assert_eq!(data.active, 1);
        assert_eq!(
            data.rows(),
            vec![Node::Project(0), Node::Chat(1), Node::Chat(0)]
        );
        assert_eq!(data.chats[1].trim, Some((1., 4.)));
        assert_eq!(data.chats[1].messages[0].1, "Trim it");
    }

    #[test]
    fn moving_chats_preserves_pending_requests_and_drafts() {
        let mut data = Workspace::default();
        data.projects.push(Project {
            name: "Trailer".into(),
            collapsed: true,
            ..Default::default()
        });
        let id = data.add_chat(0);
        data.chats[id].busy = true;
        data.chats[id].draft = "Next shot".into();
        data.move_chat(id, 1);
        data.active = data.add_chat(1);
        data.chats[id].messages.push((false, "Ready".into(), None));
        assert!(data.chats[id].busy);
        assert_eq!(data.chats[id].draft, "Next shot");
        assert!(data.chats[data.active].messages.is_empty());
        assert_eq!(
            data.rows(),
            vec![
                Node::Project(1),
                Node::Chat(2),
                Node::Chat(1),
                Node::Project(0),
                Node::Chat(0)
            ]
        );
        data.projects[0].collapsed = true;
        let saved = serde_json::to_vec(&data).unwrap();
        let restored: Workspace = serde_json::from_slice(&saved).unwrap();
        assert_eq!(
            restored.rows(),
            vec![
                Node::Project(1),
                Node::Chat(2),
                Node::Chat(1),
                Node::Project(0)
            ]
        );
        assert_eq!(restored.chats[id].messages[0].1, "Ready");
        assert!(!restored.chats[id].busy);
    }

    #[test]
    fn broken_references_do_not_discard_history() {
        let mut data = Workspace {
            active: 10,
            ..Default::default()
        };
        data.chats[0].project = 42;
        data.chats[0].name = "Important".into();
        assert!(data.migrate_projects());
        assert_eq!(data.chats[data.active].name, "Important");
        assert_eq!(data.chats[0].project, 0);
    }

    #[test]
    fn removing_other_projects_preserves_active_chat_and_pending_reply_id() {
        let mut data = Workspace::default();
        let p = data.add_project("Campaign".into());
        data.active = data.add_chat(p);
        data.chats[data.active].busy = true;
        let id = data.chats[data.active].id;
        assert!(!data.remove_node(Node::Project(0)));
        assert_eq!(data.active, 0);
        assert_eq!(data.chats[0].project, 0);
        assert_eq!(data.chats[0].id, id);
        assert!(data.chats[0].busy);
    }

    #[test]
    fn deleting_active_chat_or_final_project_maintains_valid_selection() {
        let mut data = Workspace::default();
        data.active = data.add_chat(0);
        data.chats[0].draft = "Keep this".into();
        assert!(data.remove_node(Node::Chat(1)));
        assert_eq!(data.chats[data.active].draft, "Keep this");
        assert!(data.remove_node(Node::Project(0)));
        assert_eq!(data.projects.len(), 1);
        assert_eq!(data.chats.len(), 1);
        assert_eq!(data.chats[data.active].project, 0);
        assert!(data.chats[data.active].draft.is_empty());
    }

    #[test]
    fn duplicate_forks_history_without_live_jobs() {
        let mut data = Workspace::default();
        let source = data.add_chat(0);
        data.chats[source].busy = true;
        data.chats[source].draft = "private draft".into();
        data.chats[source]
            .messages
            .push((true, "Earlier".into(), None));
        let copied = data.duplicate(Node::Chat(source));
        assert_ne!(data.chats[source].id, data.chats[copied].id);
        assert!(!data.chats[copied].busy);
        assert!(data.chats[copied].draft.is_empty());
        assert_eq!(data.chats[copied].messages.len(), 1);
        data.active = source;
        let copied = data.duplicate(Node::Project(0));
        assert_eq!(data.chats[copied].project, 1);
        assert_ne!(data.chats[copied].id, data.chats[source].id);
        assert_eq!(data.chats[copied].messages[0].1, "Earlier");
    }
}
