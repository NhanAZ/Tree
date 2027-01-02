#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod admin;
mod chart;
mod delete;
mod icons;
mod index;
mod indexing;
mod input;
mod journal;
mod scan;
mod scrollbar;
mod shadcn;
mod theme;
mod tray;
mod treemap;
mod ui;
mod watch;

use delete::Mode;
use gpui::{prelude::*, *};
use index::{Id, Index};
use scan::Progress;
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Drives,
    Settings,
    Shortcuts,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Tree,
    Treemap,
    Largest,
}

struct Tree {
    theme: theme::Theme,
    colors: &'static theme::Colors,
    elevated: bool,
    admin_ready: bool,
    directory_only: bool,
    active: bool,
    restarting: bool,
    focus: FocusHandle,
    input: Entity<input::TextInput>,
    scroll: UniformListScrollHandle,
    drag: Option<scrollbar::Drag>,
    root: PathBuf,
    index: Arc<Index>,
    rows: Vec<Id>,
    open: HashSet<Id>,
    selected: Option<usize>,
    query: String,
    search_token: Arc<AtomicBool>,
    searching: bool,
    menu: Option<Menu>,
    view: ViewMode,
    map_root: Id,
    map_selection: Option<Id>,
    map_hover: Option<Id>,
    sidebar: bool,
    hovered: Option<Id>,
    drives: Vec<String>,
    confirmation: Option<Mode>,
    progress: Arc<Progress>,
    scanning: bool,
    partial: bool,
    journal_used: bool,
    cached: bool,
    refreshing: bool,
    watching: bool,
    cache_enabled: bool,
    live: bool,
    tray: bool,
    startup: bool,
    cache_write: Arc<AtomicBool>,
    session: Arc<AtomicBool>,
    deleting: Option<Mode>,
    started: Instant,
    elapsed: Duration,
    error: Option<String>,
    notice: Option<String>,
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.session.store(true, Relaxed);
        self.progress.cancel.store(true, Relaxed);
        self.search_token.store(true, Relaxed);
        self.cache_write.store(true, Relaxed);
    }
}

impl Tree {
    fn new(root: PathBuf, background: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let theme = theme::Theme::load();
        let colors = theme.colors(window.appearance());
        colors.install(cx);
        let input = cx.new(|cx| input::new(cx, colors));
        cx.observe_window_appearance(window, |this, window, cx| {
            this.apply_colors(window, cx);
        })
        .detach();
        cx.observe_window_activation(window, |this, window, _| {
            this.active = window.is_window_active();
        })
        .detach();
        cx.observe(&input, |this, field, cx| {
            let text = field.read(cx).content.to_string();
            if this.query != text {
                this.query = text;
                this.search(cx);
            }
            cx.notify();
        })
        .detach();
        let focus = cx.focus_handle();
        focus.focus(window);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| {
                if this.deleting.is_some() {
                    this.notice = Some("Wait for deletion to finish before closing Tree.".into());
                    cx.notify();
                    return false;
                }
                if this.tray && tray::hide(window) {
                    return false;
                }
                this.progress.cancel.store(true, Relaxed);
                true
            })
            .unwrap_or(true)
        });
        let elevated = admin::elevated();
        let tray = !elevated
            && (background || theme::preference("Tray", false))
            && tray::configure(window, true);
        if background && !tray {
            window.activate_window();
        }
        let mut view = Self {
            theme,
            colors,
            elevated,
            admin_ready: elevated,
            directory_only: false,
            active: !background,
            tray,
            startup: tray::startup(),
            restarting: false,
            focus,
            input,
            scroll: UniformListScrollHandle::new(),
            drag: None,
            root: root.clone(),
            index: Arc::default(),
            rows: vec![],
            open: HashSet::new(),
            selected: None,
            query: String::new(),
            search_token: Arc::default(),
            searching: false,
            menu: None,
            view: ViewMode::Tree,
            map_root: 0,
            map_selection: None,
            map_hover: None,
            sidebar: true,
            hovered: None,
            drives: vec![],
            confirmation: None,
            progress: Arc::default(),
            scanning: false,
            partial: false,
            journal_used: false,
            cached: false,
            refreshing: false,
            watching: false,
            cache_enabled: theme::preference("Cache", true),
            live: theme::preference("Live", true),
            cache_write: Arc::default(),
            session: Arc::default(),
            deleting: None,
            started: Instant::now(),
            elapsed: Duration::ZERO,
            error: None,
            notice: None,
        };
        if !elevated {
            view.start(root, cx);
        }
        view
    }

    fn apply_colors(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.colors = self.theme.colors(window.appearance());
        self.colors.install(cx);
        self.input.update(cx, |input, cx| {
            input.colors = self.colors;
            cx.notify();
        });
        cx.notify();
    }

    fn choose_location(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.deleting.is_some() || self.restarting {
            return;
        }
        self.notice = None;
        self.view = ViewMode::Tree;
        self.clear(cx);
        self.directory_only = false;
        // Selecting a different drive is not consent to a raw volume scan.
        let prompt = self.elevated && scan::is_drive(&root);
        self.begin(root, prompt, cx);
    }

    fn start(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.begin(root, false, cx);
    }

    fn begin(&mut self, root: PathBuf, prompt: bool, cx: &mut Context<Self>) {
        if self.deleting.is_some() || self.restarting {
            return;
        }
        self.menu = None;
        self.confirmation = None;
        self.admin_ready = prompt;
        self.error = None;
        self.hovered = None;
        self.progress.cancel.store(true, Relaxed);
        self.search_token.store(true, Relaxed);
        self.searching = false;
        self.selected = None;
        self.map_root = 0;
        self.map_selection = None;
        self.map_hover = None;
        self.open.clear();
        self.rows.clear();
        self.cache_write.store(true, Relaxed);
        self.index = Arc::default();
        self.root = root.clone();
        self.partial = false;
        self.scanning = !prompt;
        self.started = Instant::now();
        self.scroll = UniformListScrollHandle::new();
        self.drag = None;
        self.progress = Arc::default();
        if prompt {
            self.session.store(true, Relaxed);
            self.refreshing = false;
            self.watching = false;
            self.cached = false;
            self.journal_used = false;
            cx.notify();
        } else {
            self.launch_scan(root, cx);
        }
    }

    fn tick(&self, cx: &mut Context<Self>) {
        let token = self.progress.clone();
        cx.spawn(async move |this, cx| {
            let mut interval = Duration::from_millis(65);
            loop {
                cx.background_executor().timer(interval).await;
                if !this
                    .update(cx, |this, cx| {
                        if !Arc::ptr_eq(&this.progress, &token)
                            || (!this.scanning && !this.refreshing && this.deleting.is_none())
                        {
                            return false;
                        }
                        if this.refreshing {
                            interval = Duration::from_millis(500);
                        }
                        if this.active || this.deleting.is_some() {
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            directories: true,
            files: false,
            multiple: false,
            prompt: Some("Scan folder".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = picker.await
                && let Some(root) = paths.pop()
            {
                let _ = this.update(cx, |this, cx| {
                    this.choose_location(root, cx);
                });
            }
        })
        .detach();
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.input.update(cx, |field, cx| {
            field.reset();
            cx.notify();
        });
        self.query.clear();
        self.search_token.store(true, Relaxed);
        self.searching = false;
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        self.search_preserving(None, cx);
    }

    fn search_preserving(&mut self, previous: Option<Id>, cx: &mut Context<Self>) {
        self.search_token.store(true, Relaxed);
        self.searching = false;
        self.selected = None;
        self.map_selection = None;
        self.map_hover = None;
        if previous.is_none() {
            self.scroll = UniformListScrollHandle::new();
        }
        self.drag = None;
        if self.admin_ready || self.scanning || self.error.is_some() {
            return;
        }
        if self.mapping() {
            self.rows.clear();
            return;
        }
        if !self.flat() {
            self.flatten();
            return;
        }
        self.rows.clear();
        self.searching = true;
        let query = self.query.clone();
        let largest = self.view == ViewMode::Largest;
        self.search_token = Arc::default();
        let cancel = self.search_token.clone();
        cx.spawn(async move |this, cx| {
            if !query.is_empty() {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
            }
            if cancel.load(Relaxed) {
                return;
            }
            let Ok(tree) = this.update(cx, |this, _| this.index.clone()) else {
                return;
            };
            let flag = cancel.clone();
            let rows = cx
                .background_executor()
                .spawn(async move {
                    if largest {
                        Ok(tree.largest_files(&query, &flag))
                    } else {
                        tree.try_search(&query, &flag)
                    }
                })
                .await;
            if !cancel.load(Relaxed) {
                let _ = this.update(cx, |this, cx| {
                    this.rows = rows.unwrap_or_else(|_| {
                        this.notice = Some(
                            "Not enough memory to show all results. Narrow the search.".into(),
                        );
                        Vec::new()
                    });
                    this.selected =
                        previous.and_then(|id| this.rows.iter().position(|&item| item == id));
                    this.searching = false;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn flatten(&mut self) {
        self.rows.clear();
        let mut stack = vec![self.index.children(0).iter()];
        while let Some(level) = stack.last_mut() {
            if let Some(&id) = level.next() {
                self.rows.push(id);
                if self.open.contains(&id) {
                    stack.push(self.index.children(id).iter());
                }
            } else {
                stack.pop();
            }
        }
    }

    fn chosen(&self) -> Option<Id> {
        if self.mapping() {
            return self.map_selection;
        }
        self.selected.and_then(|i| self.rows.get(i).copied())
    }

    fn mapping(&self) -> bool {
        self.view == ViewMode::Treemap && self.query.is_empty()
    }

    fn change_view(&mut self, view: ViewMode, cx: &mut Context<Self>) {
        let chosen = self.chosen();
        if view == ViewMode::Treemap && !self.query.is_empty() {
            self.clear(cx);
        } else if view == self.view {
            return;
        }
        if view == ViewMode::Tree
            && self.mapping()
            && let Some(id) = self
                .map_selection
                .or((self.map_root != 0).then_some(self.map_root))
        {
            self.reveal(id, cx);
            return;
        }
        if view == ViewMode::Treemap
            && let Some(id) = chosen
        {
            let n = self.index.node(id);
            self.map_root = if n.dir { id } else { n.parent };
        }
        self.view = view;
        self.search(cx);
        cx.notify();
    }

    fn flat(&self) -> bool {
        self.view == ViewMode::Largest || !self.query.is_empty()
    }

    fn reveal(&mut self, id: Id, cx: &mut Context<Self>) {
        self.clear(cx);
        self.view = ViewMode::Tree;
        self.map_selection = None;
        let mut parent = self.index.node(id).parent;
        while parent != 0 {
            self.open.insert(parent);
            parent = self.index.node(parent).parent;
        }
        self.flatten();
        self.selected = self.rows.iter().position(|&x| x == id);
        if let Some(at) = self.selected {
            self.scroll
                .scroll_to_item_strict(at, ScrollStrategy::Center);
        }
        self.notice = None;
        cx.notify();
    }

    fn activate(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(&id) = self.rows.get(row) else {
            return;
        };
        self.selected = Some(row);
        if self.flat() {
            self.reveal(id, cx);
        } else if !self.index.children(id).is_empty() {
            if !self.open.remove(&id) {
                self.open.insert(id);
            }
            self.flatten();
        }
        cx.notify();
    }

    fn ask(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.cached {
            self.notice = Some("Wait for a fresh scan before deleting items.".into());
            cx.notify();
        } else if self.chosen().is_some() && self.deleting.is_none() {
            self.focus.focus(window);
            self.confirmation = Some(mode);
            self.menu = None;
            cx.notify();
        }
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(mode)) = (self.chosen(), self.confirmation.take()) else {
            return;
        };
        let index = self.index.clone();
        self.deleting = Some(mode);
        self.cache_write.store(true, Relaxed);
        if !self.elevated
            && let Some(path) = index::cache::location(&self.root)
        {
            let _ = index::cache::invalidate(&path);
        }
        self.notice = None;
        self.progress.cancel.store(true, Relaxed);
        self.search_token.store(true, Relaxed);
        self.progress = Arc::default();
        let progress = self.progress.clone();
        let task = std::thread::spawn(move || delete::remove(&index, id, mode, &progress));
        self.tick(cx);
        cx.spawn(async move |this, cx| {
            while !task.is_finished() {
                cx.background_executor()
                    .timer(Duration::from_millis(30))
                    .await;
            }
            let outcome = task
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Deletion interrupted")));
            // Give cancelled readers a short, non-blocking grace period.
            for _ in 0..10 {
                if outcome.is_err()
                    || this
                        .update(cx, |this, _| Arc::strong_count(&this.index) == 1)
                        .unwrap_or(true)
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(30))
                    .await;
            }
            let _ = this.update(cx, |this, cx| {
                this.deleting = None;
                let complete = outcome.is_ok();
                this.notice = Some(match outcome {
                    Ok(()) if mode == Mode::Recycle => "Moved to the Recycle Bin".into(),
                    Ok(()) => "Permanently deleted".into(),
                    Err(e) => format!("Deletion incomplete. {e:#}"),
                });
                if complete && let Some(index) = Arc::get_mut(&mut this.index) {
                    index.detach(id);
                    if this.map_root != 0 && index.name(this.map_root).is_empty() {
                        this.map_root = 0;
                    }
                    this.selected = None;
                    this.hovered = None;
                    this.map_hover = None;
                    this.open.retain(|&item| !index.name(item).is_empty());
                    this.search(cx);
                    if !this.elevated && this.cache_enabled && scan::fixed(&this.root) {
                        this.save_index(cx);
                    }
                    cx.notify();
                } else {
                    // A failed deletion may be partial. Don't automatically
                    // launch an expensive drive scan or allow stale deletions.
                    this.session.store(true, Relaxed);
                    this.watching = false;
                    this.cached = true;
                    this.search(cx);
                    this.notice
                        .get_or_insert_default()
                        .push_str(". Read only. Press F5 to refresh.");
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if self.deleting.is_some() || self.restarting {
            return;
        }
        if k.key == "escape" {
            if self.confirmation.take().is_none() && self.menu.is_none() {
                self.focus.focus(window);
                if !self.query.is_empty() {
                    self.clear(cx);
                    self.search(cx);
                } else {
                    self.selected = None;
                    self.map_selection = None;
                    self.notice = None;
                }
            }
            self.menu = None;
        } else if self.confirmation.is_some() || self.menu.is_some() {
            return;
        } else if k.modifiers.control && k.key == "f" {
            self.input.focus_handle(cx).focus(window);
        } else if k.key == "f5" && !self.admin_ready {
            self.rescan(cx);
        } else if !self.admin_ready && self.mapping() && !self.scanning && self.error.is_none() {
            if self.input.focus_handle(cx).is_focused(window) {
                return;
            }
            self.map_key(k, window, cx);
        } else if !self.rows.is_empty() {
            if self.input.focus_handle(cx).is_focused(window)
                && !matches!(k.key.as_str(), "down" | "enter")
            {
                return;
            }
            let row = self.selected.unwrap_or(0);
            match k.key.as_str() {
                "up" | "down" => {
                    self.focus.focus(window);
                    let next = if self.selected.is_none() {
                        0
                    } else if k.key == "up" {
                        row.saturating_sub(1)
                    } else {
                        (row + 1).min(self.rows.len() - 1)
                    };
                    self.selected = Some(next);
                    self.scroll.scroll_to_item(next, ScrollStrategy::Center);
                }
                "enter" => {
                    self.focus.focus(window);
                    self.activate(row, cx);
                }
                "right" if !self.flat() && !self.open.contains(&self.rows[row]) => {
                    self.activate(row, cx)
                }
                "left" if !self.flat() => {
                    let id = self.rows[row];
                    if self.open.contains(&id) {
                        self.activate(row, cx);
                    } else if let Some(i) = self
                        .rows
                        .iter()
                        .position(|&x| x == self.index.node(id).parent)
                    {
                        self.selected = Some(i);
                        self.scroll.scroll_to_item(i, ScrollStrategy::Center);
                    }
                }
                "delete" => self.ask(
                    if k.modifiers.shift {
                        Mode::Permanent
                    } else {
                        Mode::Recycle
                    },
                    window,
                    cx,
                ),
                _ => return,
            }
        }
        cx.notify();
    }
}

fn main() {
    // Leave scheduler capacity for the desktop during sorts and searches.
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(
            std::thread::available_parallelism()
                .map_or(2, usize::from)
                .min(6),
        )
        .build_global();
    let arg = std::env::args_os().nth(1);
    let background = arg.as_deref() == Some(std::ffi::OsStr::new("--tray")) && !admin::elevated();
    if (background || arg.is_none()) && !admin::elevated() && tray::reopen(background) {
        return;
    }
    let root = arg
        .filter(|p| p != "--tray")
        .and_then(|p| std::path::absolute(p).ok())
        .unwrap_or_else(|| {
            PathBuf::from(format!(
                "{}\\",
                std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into())
            ))
        });
    Application::new()
        .with_assets(icons::Assets)
        .run(move |cx| {
            gpui_component::init(cx);
            input::bind(cx);
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let display = cx.primary_display().expect("primary display").bounds().size;
            let bounds = Bounds::centered(
                None,
                size(
                    px(1160.).min(display.width * 0.94),
                    px(764.).min(display.height * 0.89),
                ),
                cx,
            );
            cx.open_window(
                WindowOptions {
                    show: !background,
                    focus: !background,
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Tree".into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    window_min_size: Some(size(px(780.), px(480.))),
                    ..Default::default()
                },
                move |window, cx| cx.new(|cx| Tree::new(root, background, window, cx)),
            )
            .expect("open Tree");
            if !background {
                cx.activate(true);
            }
        });
}
