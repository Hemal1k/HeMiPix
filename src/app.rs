//! The window of HeMiPix: the photos to convert on the left, the settings on the right, the progress and the Convert
//! button at the bottom; the crop editor in the whole window. Laid out like HeMiUnlocker and the settings of HeMiDock:
//! a large title, small semibold section headers, cards with a frame.

use crate::convert::{self, CropRect, Done, Event, Fail, Format, Job, Preview};
use crate::crop::{Editor, FrameDrag, Ratio};
use crate::deps::{self, Missing};
use crate::i18n::{self, tr};
use crate::settings::{Existing, Output, Settings};
use crate::theme::{self, Color32, Palette, fonts, glyph};
use crate::ui::{self, Btn, Tone, card, row, section, text};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// Problems and ideas: the Issues of the project on GitHub (no e-mail address in the public code).
const CONTACT: &str = "github.com/Hemal1k/HeMiPix/issues";
const RELEASES: &str = "github.com/Hemal1k/HeMiPix/releases";
const PROJECT: &str = "github.com/Hemal1k/HeMiPix";
/// The longer side of the preview in the crop editor.
const PREVIEW: u32 = 1800;
/// Set by the threads (a converted photo, a preview, the extensions): the window looks at their results.
static DIRTY: AtomicBool = AtomicBool::new(false);

enum State {
    Waiting,
    Working,
    Done(Done),
    /// A file of the name exists and the setting says skip.
    Skipped,
    Failed(String),
}

struct Item {
    src: PathBuf,
    size: u64,
    state: State,
    crop: Option<CropRect>,
    /// The file made last time: converted again (after a new crop) it replaces it instead of a new name.
    last_out: Option<PathBuf>,
}

struct Run {
    stop: Arc<AtomicBool>,
    total: usize,
    finished: usize,
}

struct Toast {
    text: String,
    tone: Tone,
    until: Instant,
}

#[derive(Clone)]
enum Action {
    /// The theme or the language changed.
    SetLook(crate::look::Look),
    AddFiles,
    AddFolder,
    Remove(usize),
    Clear,
    Convert,
    Stop,
    PickOutput,
    OpenOutput,
    ShowFile(PathBuf),
    ToggleMenu,
    ToggleClassic,
    ToggleLogging,
    OpenLog,
    OpenSettingsFolder,
    About(bool),
    /// A combo box opened (its number) or closed.
    Dropdown(Option<u8>),
    Open(String),
    OpenLicences,
    /// HeMi Launcher, for the updates.
    Launcher,
    DismissToast,
    DismissCodec,
    /// The extensions of the Microsoft Store: look again and offer them, accept, install them, not now.
    ShowDeps,
    ToggleAccept,
    InstallDeps,
    CloseDeps,
    /// The crop editor: open for a photo, apply (and go on to another photo), close; a shape, turned, the whole photo.
    Crop(usize),
    CropApply(Option<usize>),
    CropClose,
    CropRatio(Ratio),
    CropTurn,
    CropReset,
}

pub struct HeMiPixApp {
    s: Settings,
    items: Vec<Item>,
    run: Option<Run>,
    tx: Sender<(u64, Event)>,
    rx: Receiver<(u64, Event)>,
    run_id: u64,
    preview_tx: Sender<(u64, Result<Preview, String>)>,
    preview_rx: Receiver<(u64, Result<Preview, String>)>,
    previews: u64,
    editor: Option<Editor>,
    p: Palette,
    source: theme::Source,
    theme_checked: Instant,
    inbox_checked: Instant,
    hwnd: isize,
    /// The theme and the language chosen in the settings.
    look: crate::look::Look,
    /// The language the window was last drawn in.
    language: u8,
    menu_on: bool,
    /// Windows 11 with the full right-click menu of Windows 10 (for this user).
    classic_on: bool,
    win11: bool,
    about: bool,
    toast: Option<Toast>,
    /// Windows could not read a photo: the Store extensions are offered.
    no_codec: bool,
    /// Where the last converted photo went (for "Open folder").
    last_out: Option<PathBuf>,
    /// The extensions for HEIC: what is missing (the dialog is open while Some), accepted, installing since.
    deps: Option<Missing>,
    deps_accept: bool,
    deps_installing: bool,
    deps_tx: Sender<Missing>,
    deps_rx: Receiver<Missing>,
    /// The open combo box: 0 theme, 1 language, 2 format, 3 save to, 4 existing file, 5 metadata.
    dropdown: Option<u8>,
    focus: FocusHandle,
    slider_focus: FocusHandle,
    list_scroll: UniformListScrollHandle,
}

impl HeMiPixApp {
    pub fn new(paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut look = crate::look::Look::load();
        look.language = crate::i18n::start_shared(look.language);
        crate::i18n::watch_shared();
        let source = theme::read_source(look.theme);
        let p = theme::palette(&source);
        let hwnd = window_hwnd(window);
        theme::style_window(hwnd, &p);
        apply_component_theme(&p, cx);
        let (tx, rx) = channel();
        let (preview_tx, preview_rx) = channel();
        let (deps_tx, deps_rx) = channel();
        // the results of the threads, the language and the theme: looked at often while something runs, else seldom
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(fast) = this.update_in(cx, |app, window, cx| app.tick(window, cx)) else {
                    break;
                };
                let wait = if fast { 80 } else { 400 };
                cx.background_executor()
                    .timer(Duration::from_millis(wait))
                    .await;
            }
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut app = HeMiPixApp {
            s: Settings::load(),
            items: Vec::new(),
            run: None,
            tx,
            rx,
            run_id: 0,
            preview_tx,
            preview_rx,
            previews: 0,
            editor: None,
            p,
            source,
            theme_checked: Instant::now(),
            inbox_checked: Instant::now(),
            hwnd,
            language: look.language,
            look,
            menu_on: crate::shell_menu::is_on(),
            classic_on: crate::shell_menu::classic_is_on(),
            win11: crate::sys::windows_11(),
            about: false,
            toast: None,
            no_codec: false,
            last_out: None,
            deps: None,
            deps_accept: false,
            deps_installing: false,
            deps_tx,
            deps_rx,
            dropdown: None,
            focus,
            slider_focus: cx.focus_handle(),
            list_scroll: UniformListScrollHandle::new(),
        };
        crate::log::set(app.s.logging);
        crate::log::catch_panics();
        app.check_deps();
        app.add(paths);
        app
    }

    /// One look at what changed; true while something runs (then the next look comes soon).
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let dirty = DIRTY.swap(false, Ordering::Relaxed);
        let mut changed = dirty || self.toast.is_some();
        self.poll();
        // another HeMi app switched the shared language: this app's setting follows it
        if self.look.language != crate::i18n::choice() {
            self.look.language = crate::i18n::choice();
            let _ = self.look.save();
        }
        if self.language != self.look.language {
            self.language = self.look.language;
            changed = true;
        }
        changed |= self.follow_theme(cx);
        // photos other starts of HeMiPix left (the File Explorer item)
        if self.inbox_checked.elapsed() >= Duration::from_millis(400) && self.run.is_none() {
            self.inbox_checked = Instant::now();
            let sent = crate::inbox::take();
            if !sent.is_empty() {
                self.add(sent);
                window.activate_window();
                changed = true;
            }
        }
        if changed || self.run.is_some() {
            cx.notify();
        }
        self.run.is_some()
            || self.deps_installing
            || self.editor.as_ref().is_some_and(|e| e.loading())
    }

    // ------------------------------------------------------------------ the list

    /// Adds photos, and the photos of folders (with their subfolders; from folders not the files that already are of the
    /// chosen format – chosen or dropped one by one they may be, to make them smaller or to crop them).
    fn add(&mut self, paths: Vec<PathBuf>) {
        let mut known: HashSet<String> = self.items.iter().map(|i| key(&i.src)).collect();
        let mut found = Vec::new();
        for p in paths {
            if p.is_dir() {
                walk(&p, 0, self.s.format, &mut found);
            } else if convert::is_input(&p) {
                found.push(p);
            }
        }
        for f in found {
            if known.insert(key(&f)) {
                let size = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
                self.items.push(Item {
                    src: f,
                    size,
                    state: State::Waiting,
                    crop: None,
                    last_out: None,
                });
                self.about = false;
            }
        }
    }

    fn pending(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.state, State::Waiting | State::Failed(_)))
            .count()
    }

    /// Where each waiting photo goes, by the settings; photos whose new file exists are skipped when asked.
    fn plan(&mut self) -> Result<Vec<Job>, String> {
        // the originals in the list are never a target: "Replace" must not overwrite the photo of another row
        let mut taken: HashSet<String> = self.items.iter().map(|i| key(&i.src)).collect();
        let mut jobs = Vec::new();
        for (id, item) in self.items.iter_mut().enumerate() {
            if !matches!(item.state, State::Waiting | State::Failed(_)) {
                continue;
            }
            // converted before (and cropped anew since): the same file again – unless another format was chosen since
            // (its data would go into a file of the old extension)
            if let Some(prev) = item
                .last_out
                .clone()
                .filter(|p| self.s.format.is(p) && !taken.contains(&key(p)))
            {
                taken.insert(key(&prev));
                item.state = State::Waiting;
                jobs.push(Job {
                    id,
                    src: item.src.clone(),
                    dst: prev,
                    crop: item.crop,
                });
                continue;
            }
            let dir = match self.s.output {
                Output::Same => item.src.parent().map(Path::to_path_buf).unwrap_or_default(),
                Output::Subfolder => item
                    .src
                    .parent()
                    .map(|d| d.join(self.s.format.label().to_uppercase()))
                    .unwrap_or_default(),
                Output::Folder => self.s.folder.clone().ok_or(tr(
                    "Choose the folder for the new files.",
                    "Vyber složku pro nové soubory.",
                ))?,
            };
            if !dir.is_dir() {
                std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            let stem = item
                .src
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "photo".into());
            let ext = self.s.format.ext();
            let first = dir.join(format!("{stem}.{ext}"));
            let same = key(&first) == key(&item.src);
            let free = |p: &Path, taken: &HashSet<String>| !p.exists() && !taken.contains(&key(p));
            let dst = match self.s.existing {
                Existing::Replace if !same && !taken.contains(&key(&first)) => first,
                Existing::Skip if first.exists() || taken.contains(&key(&first)) => {
                    crate::log::write(&format!(
                        "Skipped {} – {} exists",
                        item.src.display(),
                        first.display()
                    ));
                    item.state = State::Skipped;
                    continue;
                }
                _ if free(&first, &taken) && !same => first,
                _ => (2..)
                    .map(|n| dir.join(format!("{stem} ({n}).{ext}")))
                    .find(|p| free(p, &taken))
                    .unwrap(),
            };
            taken.insert(key(&dst));
            item.state = State::Waiting;
            jobs.push(Job {
                id,
                src: item.src.clone(),
                dst,
                crop: item.crop,
            });
        }
        Ok(jobs)
    }

    fn start(&mut self) {
        let jobs = match self.plan() {
            Ok(j) => j,
            Err(e) => return self.toast(e, Tone::Critical),
        };
        if jobs.is_empty() {
            return self.toast(
                tr(
                    "Nothing to convert – the files exist already.",
                    "Není co převádět – soubory už existují.",
                ),
                Tone::Caution,
            );
        }
        self.save_settings();
        let quality = if self.s.format.lossy() {
            format!(", quality {}", self.s.quality)
        } else {
            String::new()
        };
        crate::log::write(&format!(
            "Converting {} photo(s) to {}{quality}",
            jobs.len(),
            self.s.format.label()
        ));
        self.run_id += 1;
        let stop = Arc::new(AtomicBool::new(false));
        self.run = Some(Run {
            stop: stop.clone(),
            total: jobs.len(),
            finished: 0,
        });
        self.no_codec = false;
        let (tx, id) = (self.tx.clone(), self.run_id);
        let (inner_tx, inner_rx) = channel::<Event>();
        // the events of this run, marked with its number (a stopped run may still finish a photo or two)
        std::thread::spawn(move || {
            for ev in inner_rx {
                if tx.send((id, ev)).is_err() {
                    break;
                }
            }
        });
        convert::run(jobs, self.s.options(), stop, inner_tx, || {
            DIRTY.store(true, Ordering::Relaxed)
        });
    }

    fn poll(&mut self) {
        while let Ok((id, ev)) = self.rx.try_recv() {
            match ev {
                Event::Started(i) => {
                    if let Some(item) = self.items.get_mut(i) {
                        item.state = State::Working;
                    }
                }
                Event::Finished(i, r) => {
                    if id == self.run_id
                        && let Some(run) = &mut self.run
                    {
                        run.finished += 1;
                    }
                    let format = self.s.format.label();
                    let Some(item) = self.items.get_mut(i) else {
                        continue;
                    };
                    item.state = match r {
                        Ok(d) => {
                            crate::log::write(&format!(
                                "Converted {} → {} ({format}, {} → {}{})",
                                item.src.display(),
                                d.out.display(),
                                size_text(d.in_size),
                                size_text(d.out_size),
                                d.note.map(|n| format!(", {n}")).unwrap_or_default()
                            ));
                            self.last_out = Some(d.out.clone());
                            item.last_out = Some(d.out.clone());
                            State::Done(d)
                        }
                        Err(Fail::NoCodec) => {
                            crate::log::write(&format!(
                                "Failed {}: no codec – Windows cannot read this photo",
                                item.src.display()
                            ));
                            self.no_codec = true;
                            State::Failed(
                                tr(
                                    "Windows cannot read this photo.",
                                    "Windows tuhle fotku neumí přečíst.",
                                )
                                .into(),
                            )
                        }
                        Err(Fail::Msg(m)) => {
                            crate::log::write(&format!("Failed {}: {m}", item.src.display()));
                            State::Failed(m)
                        }
                    };
                }
                Event::AllDone => {
                    if id != self.run_id {
                        continue;
                    }
                    // photos a stop left out wait again
                    for item in &mut self.items {
                        if matches!(item.state, State::Working) {
                            item.state = State::Waiting;
                        }
                    }
                    let stopped = self
                        .run
                        .take()
                        .is_some_and(|r| r.stop.load(Ordering::Relaxed));
                    let failed = self
                        .items
                        .iter()
                        .filter(|i| matches!(i.state, State::Failed(_)))
                        .count();
                    let ok = self
                        .items
                        .iter()
                        .filter(|i| matches!(i.state, State::Done(_)))
                        .count();
                    crate::log::write(&format!(
                        "{}: {ok} converted, {failed} failed",
                        if stopped { "Stopped" } else { "Finished" }
                    ));
                    if stopped {
                        self.toast(tr("Stopped.", "Zastaveno."), Tone::Caution);
                    } else if failed > 0 {
                        let t = tr(
                            "{ok} converted, {bad} failed.",
                            "Převedeno {ok}, nepovedlo se {bad}.",
                        );
                        self.toast(
                            t.replace("{ok}", &ok.to_string())
                                .replace("{bad}", &failed.to_string()),
                            Tone::Caution,
                        );
                    } else {
                        self.toast(tr("All done.", "Hotovo."), Tone::Success);
                    }
                }
            }
        }
        while let Ok(m) = self.deps_rx.try_recv() {
            if self.deps_installing {
                if !m.any() {
                    self.deps_installing = false;
                    self.deps = None;
                    self.no_codec = false;
                    self.toast(
                        tr(
                            "The extensions are installed – HEIC works now.",
                            "Rozšíření jsou nainstalovaná – HEIC teď funguje.",
                        ),
                        Tone::Success,
                    );
                }
            } else if m.any() {
                self.deps = Some(m);
            }
        }
        while let Ok((generation, r)) = self.preview_rx.try_recv() {
            let Some(ed) = &mut self.editor else { continue };
            if ed.generation != generation {
                continue;
            }
            match r {
                Ok(p) => {
                    let crop = self.items.get(ed.idx).and_then(|i| i.crop);
                    ed.loaded(p, crop);
                }
                Err(e) => ed.error = Some(e),
            }
        }
        if self
            .toast
            .as_ref()
            .is_some_and(|t| Instant::now() > t.until)
        {
            self.toast = None;
        }
    }

    fn toast(&mut self, text: impl Into<String>, tone: Tone) {
        let text = text.into();
        if tone == Tone::Critical {
            crate::log::write(&format!("Error: {text}"));
        }
        self.toast = Some(Toast {
            text,
            tone,
            until: Instant::now() + Duration::from_secs(6),
        });
    }

    /// Saves the settings; when that fails, a note says so (the settings still apply until HeMiPix ends).
    fn save_settings(&mut self) {
        if let Err(e) = self.s.save() {
            self.save_failed(&e);
        }
    }

    /// A web page or a file by its default program; a note when Windows could not open it.
    fn open_target(&mut self, target: &str) {
        if !crate::sys::open(target) {
            self.toast(
                tr(
                    "Windows could not open it.",
                    "Windows to nedokázal otevřít.",
                ),
                Tone::Critical,
            );
        }
    }

    fn show_file(&mut self, file: &Path) {
        if let Err(e) = show_in_explorer(file) {
            let t = tr(
                "File Explorer could not be opened: {e}",
                "Průzkumník souborů se nepodařilo otevřít: {e}",
            );
            self.toast(t.replace("{e}", &e.to_string()), Tone::Critical);
        }
    }

    fn save_failed(&mut self, e: &std::io::Error) {
        let t = tr(
            "The settings could not be saved: {e}",
            "Nastavení se nepodařilo uložit: {e}",
        );
        self.toast(t.replace("{e}", &e.to_string()), Tone::Caution);
    }

    /// Asks on another thread what of the HEIC extensions is missing (the answer opens the dialog when something is).
    fn check_deps(&self) {
        let tx = self.deps_tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(deps::check());
            DIRTY.store(true, Ordering::Relaxed);
        });
    }

    /// The crop editor for photo `idx`; its preview is made on another thread.
    fn open_editor(&mut self, idx: usize) {
        let Some(item) = self.items.get(idx) else {
            return;
        };
        self.previews += 1;
        self.editor = Some(Editor::new(idx, self.previews));
        let (src, tx, generation) = (item.src.clone(), self.preview_tx.clone(), self.previews);
        std::thread::spawn(move || {
            let r = convert::preview(&src, PREVIEW).map_err(|e| match e {
                Fail::NoCodec => tr(
                    "Windows cannot read this photo.",
                    "Windows tuhle fotku neumí přečíst.",
                )
                .to_string(),
                Fail::Msg(m) => m,
            });
            let _ = tx.send((generation, r));
            DIRTY.store(true, Ordering::Relaxed);
        });
    }

    /// Light / dark or the accent color changed (in Windows or in the settings of the app): the new colors at once.
    fn follow_theme(&mut self, cx: &mut Context<Self>) -> bool {
        if self.theme_checked.elapsed() < Duration::from_secs(2) {
            return false;
        }
        self.theme_checked = Instant::now();
        let source = theme::read_source(self.look.theme);
        if source == self.source {
            return false;
        }
        self.source = source;
        self.p = theme::palette(&source);
        theme::style_window(self.hwnd, &self.p);
        apply_component_theme(&self.p, cx);
        true
    }

    fn pick_files(&self, window: &Window) -> Option<Vec<PathBuf>> {
        rfd::FileDialog::new()
            .set_parent(window)
            .set_title(tr("Choose photos", "Vyber fotky"))
            .add_filter(tr("Photos", "Fotky"), convert::INPUTS)
            .pick_files()
    }

    fn pick_folder(&self, window: &Window, title: &str) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_parent(window)
            .set_title(title)
            .pick_folder()
    }

    /// A click that does `a`.
    fn on(cx: &Context<Self>, a: Action) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
            this.act(vec![a.clone()], window, cx)
        })
    }

    /// A combo box (`which` as in `dropdown`); a choice runs `choose`, which may change the settings (saved then).
    #[allow(clippy::too_many_arguments)]
    fn combo(
        &self,
        cx: &Context<Self>,
        which: u8,
        id: &'static str,
        current: usize,
        items: &[&str],
        width: f32,
        choose: impl Fn(&mut Self, usize) -> Vec<Action> + 'static,
    ) -> Div {
        let open = self.dropdown == Some(which);
        let choose = cx.listener(move |this: &mut Self, i: &usize, window, cx| {
            let before = this.s.clone();
            let mut acts = vec![Action::Dropdown(None)];
            acts.extend(choose(this, *i));
            if this.s != before {
                this.save_settings();
            }
            this.act(acts, window, cx);
        });
        let close = cx.listener(|this: &mut Self, _: &MouseDownEvent, _, cx| {
            this.dropdown = None;
            cx.notify();
        });
        ui::dropdown(
            id,
            &self.p,
            current,
            items,
            width,
            open,
            Self::on(cx, Action::Dropdown(if open { None } else { Some(which) })),
            close,
            move |i, window, cx| choose(&i, window, cx),
        )
    }

    // ------------------------------------------------------------------ the window

    /// The title over the whole window, the settings button on the right – as in HeMiUnlocker.
    fn header(&self, cx: &Context<Self>) -> Div {
        let p = self.p;
        let title = if self.about {
            tr("Settings", "Nastavení")
        } else if self.editor.is_some() {
            tr("Crop", "Oříznout")
        } else {
            "HeMiPix"
        };
        let mut h = div()
            .w_full()
            .flex_none()
            .h(px(40.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0));
        if self.about || self.editor.is_some() {
            let back = if self.editor.is_some() {
                Action::CropClose
            } else {
                Action::About(false)
            };
            h = h.child(
                Btn::new("back", "")
                    .icon(glyph::BACK)
                    .subtle()
                    .render(&p, Self::on(cx, back)),
            );
        }
        h = h.child(ui::title(title, p.text).flex_none());
        if let Some(ed) = &self.editor {
            // the other photos without leaving the editor (the frame is kept)
            let n = self.items.len();
            let name = self
                .items
                .get(ed.idx)
                .and_then(|i| i.src.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            h = h
                .child(div().w(px(12.0)))
                .child(ui::line(name, 14.0, p.text2).flex_1())
                .child(
                    Btn::new("prev", "")
                        .icon(glyph::PREVIOUS)
                        .subtle()
                        .enabled(ed.idx > 0)
                        .tip(tr("Previous photo", "Předchozí fotka"))
                        .render(
                            &p,
                            Self::on(cx, Action::CropApply(ed.idx.checked_sub(1))),
                        ),
                )
                .child(text(format!("{} / {}", ed.idx + 1, n), 13.0, p.text2).flex_none())
                .child(
                    Btn::new("next", "")
                        .icon(glyph::NEXT)
                        .subtle()
                        .enabled(ed.idx + 1 < n)
                        .tip(tr("Next photo", "Další fotka"))
                        .render(&p, Self::on(cx, Action::CropApply(Some(ed.idx + 1)))),
                );
        } else {
            h = h.child(div().flex_1());
            if !self.about {
                h = h.child(
                    Btn::new("settings", "")
                        .icon(glyph::SETTINGS)
                        .subtle()
                        .render(&p, Self::on(cx, Action::About(true))),
                );
            }
        }
        h
    }

    fn about_page(&self, cx: &Context<Self>) -> Div {
        let p = self.p;
        let on_off = (tr("On", "Zapnuto"), tr("Off", "Vypnuto"));
        let mut page = div().w_full().flex().flex_col().gap(px(4.0));
        // the same at the top of every HeMi app: theme and language
        page = page.child(section(&p, tr("Appearance", "Vzhled")));
        let looks: [(u8, &str, usize, [&str; 3]); 2] = [
            (
                0,
                tr("Theme", "Motiv"),
                self.look.theme as usize,
                [
                    tr("Automatic", "Automaticky"),
                    tr("Light", "Světlý"),
                    tr("Dark", "Tmavý"),
                ],
            ),
            (
                1,
                tr("Language", "Jazyk"),
                self.look.language as usize,
                [tr("Automatic", "Automaticky"), "English", "Čeština"],
            ),
        ];
        for (which, label, current, items) in looks {
            let look = self.look;
            page = page.child(
                card(&p).child(
                    row(44.0)
                        .child(ui::line(label.to_string(), 14.0, p.text).flex_1())
                        .child(self.combo(
                            cx,
                            which,
                            if which == 0 { "theme" } else { "language" },
                            current,
                            &items,
                            220.0,
                            move |_, i| {
                                let mut l = look;
                                if which == 0 {
                                    l.theme = i as u8;
                                } else {
                                    l.language = i as u8;
                                }
                                vec![Action::SetLook(l)]
                            },
                        )),
                ),
            );
        }
        page = page.child(div().h(px(10.0)));
        page = page.child(section(&p, tr("File Explorer", "Průzkumník souborů")));
        page = page.child(ui::toggle_row(
            "menu",
            &p,
            tr("Context menu", "Kontextová nabídka"),
            None,
            self.menu_on,
            on_off,
            Self::on(cx, Action::ToggleMenu),
        ));
        // Windows 11: the item is under "Show more options" – the full menu of Windows 10 offered instead
        if self.win11 {
            page = page.child(ui::toggle_row(
                "classic",
                &p,
                tr("Full menu (as in Windows 10)", "Celá nabídka (jako ve Windows 10)"),
                Some(tr(
                    "All items at once, without “Show more options” – also those of other apps. For your account; applies after the next sign-in.",
                    "Všechny položky hned, bez „Zobrazit další možnosti“ – i ty z jiných aplikací. Pro tvůj účet; projeví se po dalším přihlášení.",
                )),
                self.classic_on,
                on_off,
                Self::on(cx, Action::ToggleClassic),
            ));
        }
        page = page.child(div().h(px(10.0)));
        page = page.child(section(&p, tr("Logging", "Logování")));
        page = page.child(
            card(&p).child(
                row(44.0)
                    .child(ui::two_lines(
                        &p,
                        tr("Logging", "Logování"),
                        tr(
                            "Conversions and errors, one log a day (the last week), no photo metadata",
                            "Převody a chyby, jeden log za den (poslední týden), žádná metadata fotek",
                        ),
                    ))
                    .child(text(
                        if self.s.logging { on_off.0 } else { on_off.1 },
                        14.0,
                        p.text,
                    ))
                    .child(ui::toggle(
                        "logging",
                        &p,
                        self.s.logging,
                        Self::on(cx, Action::ToggleLogging),
                    )),
            ),
        );
        let files: Vec<(SharedString, SharedString, ui::OnClick)> = vec![
            (
                tr("Open log", "Otevřít log").into(),
                r"Logs\log-<day>.txt".into(),
                Box::new(Self::on(cx, Action::OpenLog)),
            ),
            (
                tr("Open app folder", "Otevřít složku aplikace").into(),
                r"%AppData%\HeMi\HeMiPix".into(),
                Box::new(Self::on(cx, Action::OpenSettingsFolder)),
            ),
        ];
        page = page.child(card(&p).child(ui::button_row(&p, files)));
        page = page.child(div().h(px(10.0)));
        page = page.child(section(&p, tr("About", "O aplikaci")));
        for (label, value) in [
            (tr("Author", "Autor"), "Richard Hemala"),
            (tr("Version", "Verze"), env!("CARGO_PKG_VERSION")),
        ] {
            page = page.child(
                card(&p).child(
                    row(44.0)
                        .child(ui::line(label.to_string(), 14.0, p.text).flex_1())
                        .child(text(value, 14.0, p.text2)),
                ),
            );
        }
        // the links side by side in one card (they wrap when the window is narrow)
        let mut links: Vec<(SharedString, SharedString, ui::OnClick)> = vec![
            (
                "GitHub".into(),
                PROJECT.into(),
                Box::new(Self::on(cx, Action::Open(format!("https://{PROJECT}")))),
            ),
            (
                tr("What’s new", "Co je nového").into(),
                RELEASES.into(),
                Box::new(Self::on(cx, Action::Open(format!("https://{RELEASES}")))),
            ),
            (
                tr("Report a problem", "Nahlásit problém").into(),
                CONTACT.into(),
                Box::new(Self::on(cx, Action::Open(format!("https://{CONTACT}")))),
            ),
            (
                tr("Licenses", "Licence").into(),
                "".into(),
                Box::new(Self::on(cx, Action::OpenLicences)),
            ),
        ];
        // HeMi Launcher on this PC: the updates are its job
        if crate::launcher::exe().is_some() {
            links.insert(
                2,
                (
                    "HeMi Launcher".into(),
                    tr("Updates", "Aktualizace").into(),
                    Box::new(Self::on(cx, Action::Launcher)),
                ),
            );
        }
        page = page.child(div().h(px(6.0)));
        page = page.child(section(&p, tr("Links", "Odkazy")));
        page.child(card(&p).child(ui::button_row(&p, links)))
    }

    /// The header of the list: "Photos", how many and how big, the buttons that add photos.
    fn list_header(&self, cx: &Context<Self>) -> Div {
        let p = self.p;
        let busy = self.run.is_some();
        let mut h = div()
            .w_full()
            .flex_none()
            .h(px(32.0))
            .mb(px(4.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(ui::semibold(tr("Photos", "Fotky"), 14.0, p.text).flex_none());
        if !self.items.is_empty() {
            let total: u64 = self.items.iter().map(|i| i.size).sum();
            h = h.child(ui::line(
                format!("{} · {}", count(self.items.len()), size_text(total)),
                13.0,
                p.text2,
            ));
        }
        let add = Btn::new("add", tr("Add photos…", "Přidat fotky…"))
            .icon(glyph::ADD)
            .enabled(!busy);
        let add = if self.items.is_empty() {
            add.accent()
        } else {
            add
        };
        h = h
            .child(div().flex_1())
            .child(add.render(&p, Self::on(cx, Action::AddFiles)))
            .child(
                Btn::new("folder", tr("Folder…", "Složka…"))
                    .icon(glyph::FOLDER)
                    .enabled(!busy)
                    .render(&p, Self::on(cx, Action::AddFolder)),
            );
        if !self.items.is_empty() {
            h = h.child(
                Btn::new("clear", "")
                    .icon(glyph::DELETE)
                    .subtle()
                    .enabled(!busy)
                    .tip(tr("Clear the list", "Vyprázdnit seznam"))
                    .render(&p, Self::on(cx, Action::Clear)),
            );
        }
        h
    }

    /// The photos: a card with a row for each (only the rows in sight are made), or the hint when there are none.
    fn list(&self, cx: &Context<Self>) -> Div {
        let p = self.p;
        let body = if self.items.is_empty() {
            self.empty().into_any_element()
        } else {
            div()
                .size_full()
                .bg(p.card)
                .border_1()
                .border_color(p.card_stroke)
                .rounded(px(ui::CARD_RADIUS))
                .p(px(6.0))
                .child(
                    uniform_list(
                        "photos",
                        self.items.len(),
                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                            range.map(|i| this.row(i, cx)).collect::<Vec<_>>()
                        }),
                    )
                    .size_full()
                    .track_scroll(&self.list_scroll),
                )
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.list_header(cx))
            .child(div().flex_1().min_h_0().child(body))
    }

    fn row(&self, i: usize, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.p;
        let busy = self.run.is_some();
        let item = &self.items[i];
        let name = item
            .src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (g, color) = match &item.state {
            State::Waiting | State::Working => (glyph::PHOTO, p.text2),
            State::Done(_) => (glyph::COMPLETED, p.success),
            State::Skipped => (glyph::WARNING, p.caution),
            State::Failed(_) => (glyph::ERROR, p.critical),
        };
        let icon = div()
            .flex_none()
            .size(px(32.0))
            .flex()
            .items_center()
            .justify_center()
            .child(if matches!(item.state, State::Working) {
                ui::spinner(&p, 18.0).into_any_element()
            } else {
                ui::glyph_el(g, 18.0, color).into_any_element()
            });
        let cropped = if item.crop.is_some() {
            tr("Cropped · ", "Oříznuto · ")
        } else {
            ""
        };
        let detail = match &item.state {
            State::Done(d) => format!(
                "→ {} · {} × {}{}",
                d.out
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                d.width,
                d.height,
                d.note.map(|n| format!(" · {n}")).unwrap_or_default()
            ),
            State::Failed(e) => e.clone(),
            _ => format!(
                "{cropped}{}",
                item.src
                    .parent()
                    .map(|d| d.display().to_string())
                    .unwrap_or_default()
            ),
        };
        let detail_color = if matches!(item.state, State::Failed(_)) {
            p.critical
        } else {
            p.text2
        };
        let names = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .child(ui::line(name, 14.0, p.text))
            .child(ui::line(detail, 12.0, detail_color));
        // the result on the right
        let result = match &item.state {
            State::Done(d) => {
                let less = 100.0 - d.out_size as f64 * 100.0 / d.in_size.max(1) as f64;
                let pct = if less >= 0.5 {
                    format!("−{}", percent(&format!("{less:.0}")))
                } else {
                    format!("+{}", percent(&format!("{:.0}", -less)))
                };
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(text(
                        format!("{} → {}", size_text(d.in_size), size_text(d.out_size)),
                        13.0,
                        p.text2,
                    ))
                    .child(ui::semibold(
                        pct,
                        13.0,
                        if less >= 0.5 { p.success } else { p.text2 },
                    ))
            }
            State::Working => text(tr("Converting…", "Převádím…"), 13.0, p.accent_text),
            State::Skipped => text(
                tr("Skipped – the file exists", "Přeskočeno – soubor už existuje"),
                13.0,
                p.caution,
            ),
            _ => text(size_text(item.size), 13.0, p.text2),
        };
        let mut r = div()
            .id(("row", i))
            .w_full()
            .h(px(48.0))
            .pl(px(4.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .child(icon)
            .child(names)
            .child(div().w(px(8.0)))
            .child(result.flex_none())
            .child(div().w(px(2.0)));
        if let State::Done(d) = &item.state {
            r = r.child(
                Btn::new(("show", i), "")
                    .icon(glyph::OPEN_FOLDER)
                    .subtle()
                    .tip(tr(
                        "Show in File Explorer",
                        "Zobrazit v Průzkumníkovi souborů",
                    ))
                    .render(&p, Self::on(cx, Action::ShowFile(d.out.clone()))),
            );
        }
        if !busy {
            let tip = if item.crop.is_some() {
                tr("Cropped – change the crop", "Oříznuto – změnit ořez")
            } else {
                tr("Crop", "Oříznout")
            };
            let crop = Btn::new(("crop", i), "").icon(glyph::CROP).subtle().tip(tip);
            let crop = if item.crop.is_some() {
                crop.tint(p.accent_text)
            } else {
                crop
            };
            r = r
                .child(crop.render(&p, Self::on(cx, Action::Crop(i))))
                .child(
                    Btn::new(("remove", i), "")
                        .icon(glyph::CLOSE)
                        .subtle()
                        .tip(tr("Remove from the list", "Odebrat ze seznamu"))
                        .render(&p, Self::on(cx, Action::Remove(i))),
                );
        }
        r
    }

    fn empty(&self) -> Div {
        let p = self.p;
        div()
            .size_full()
            .border_1()
            .border_color(p.card_stroke)
            .rounded(px(ui::CARD_RADIUS))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(ui::glyph_el(glyph::PHOTO, 44.0, p.text3))
            .child(div().h(px(18.0)))
            .child(ui::semibold(
                tr("Drop photos or folders here", "Přetáhni sem fotky nebo složky"),
                16.0,
                p.text,
            ))
            .child(div().h(px(8.0)))
            .child(text(
                tr(
                    "To JPG, PNG, WebP or TIFF – all at once.",
                    "Na JPG, PNG, WebP nebo TIFF – všechny najednou.",
                ),
                13.0,
                p.text2,
            ))
    }

    /// The settings on the right: quality, where to save, what to do with an existing file, metadata.
    fn settings(&self, window: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let busy = self.run.is_some();
        let control = 168.0;
        let mut s = div().w_full().flex().flex_col().gap(px(4.0));
        s = s.child(
            div()
                .h(px(32.0))
                .mb(px(4.0))
                .flex()
                .items_center()
                .child(ui::semibold(tr("Result", "Výsledek"), 14.0, p.text)),
        );
        let formats: Vec<&str> = Format::ALL.iter().map(|f| f.label()).collect();
        let cur = Format::ALL
            .iter()
            .position(|&f| f == self.s.format)
            .unwrap_or(0);
        s = s.child(
            card(&p).child(
                row(36.0)
                    .child(ui::two_lines(
                        &p,
                        tr("Format", "Formát"),
                        tr("What the photos are converted to", "Na co se fotky převedou"),
                    ))
                    .child(
                        self.combo(cx, 2, "format", cur, &formats, control, |this, i| {
                            this.s.format = Format::ALL[i];
                            Vec::new()
                        }),
                    ),
            ),
        );
        if self.s.format.lossy() {
            let hint = match self.s.quality {
                0..=59 => tr(
                    "Small file, visibly worse picture",
                    "Malý soubor, viditelně horší obraz",
                ),
                60..=79 => tr(
                    "Smaller file, good for sharing",
                    "Menší soubor, dobré na sdílení",
                ),
                80..=90 => tr(
                    "Hard to tell from the original",
                    "Od originálu skoro k nerozeznání",
                ),
                _ => tr("Best picture, bigger file", "Nejlepší obraz, větší soubor"),
            };
            let change = cx.listener(|this: &mut Self, v: &u8, _, cx| {
                if this.s.quality != *v {
                    this.s.quality = *v;
                    this.save_settings();
                    cx.notify();
                }
            });
            s = s.child(
                card(&p)
                    .child(
                        row(32.0)
                            .child(ui::line(tr("Quality", "Kvalita"), 14.0, p.text).flex_1())
                            .child(ui::semibold(self.s.quality.to_string(), 14.0, p.text)),
                    )
                    .child(ui::slider(
                        "quality",
                        &p,
                        self.s.quality,
                        30..=100,
                        // the panel less its margins and the padding of the card
                        374.0 - 8.0 - 28.0 - 30.0 - 2.0,
                        &self.slider_focus,
                        window,
                        move |v, window, cx| change(&v, window, cx),
                    ))
                    .child(text(hint, 12.0, p.text2)),
            );
        } else {
            s = s.child(
                card(&p).child(row(36.0).child(ui::two_lines(
                    &p,
                    tr("Quality", "Kvalita"),
                    tr(
                        "Lossless – every pixel stays, the files are bigger",
                        "Bezztrátově – zůstane každý pixel, soubory jsou větší",
                    ),
                ))),
            );
        }
        s = s.child(div().h(px(14.0)));
        s = s.child(section(&p, tr("Saving", "Ukládání")));
        let folder = self.s.format.label().to_uppercase();
        let beside = if i18n::cz() {
            format!("Do složky „{folder}“")
        } else {
            format!("Folder “{folder}”")
        };
        let outputs = [
            tr("Next to the photos", "Vedle fotek"),
            beside.as_str(),
            tr("A chosen folder", "Do vybrané složky"),
        ];
        let cur = match self.s.output {
            Output::Same => 0,
            Output::Subfolder => 1,
            Output::Folder => 2,
        };
        let mut save_to = card(&p).child(
            row(36.0)
                .child(ui::line(tr("Save to", "Uložit"), 14.0, p.text).flex_1())
                .child(
                    self.combo(cx, 3, "output", cur, &outputs, control, |this, i| {
                        match i {
                            0 => this.s.output = Output::Same,
                            1 => this.s.output = Output::Subfolder,
                            _ => return vec![Action::PickOutput],
                        }
                        Vec::new()
                    }),
                ),
        );
        if self.s.output == Output::Folder
            && let Some(f) = &self.s.folder
        {
            save_to = save_to
                .child(ui::line(f.display().to_string(), 12.0, p.text2))
                .child(
                    div().pt(px(4.0)).pb(px(2.0)).flex().child(
                        Btn::new("change", tr("Change…", "Změnit…"))
                            .render(&p, Self::on(cx, Action::PickOutput)),
                    ),
                );
        }
        s = s.child(save_to);
        let existing = [
            tr("Add a number", "Přidat číslo"),
            tr("Replace it", "Nahradit"),
            tr("Skip the photo", "Fotku přeskočit"),
        ];
        let cur = match self.s.existing {
            Existing::Number => 0,
            Existing::Replace => 1,
            Existing::Skip => 2,
        };
        s = s.child(
            card(&p).child(
                row(36.0)
                    .child(
                        text(
                            tr("If the file exists", "Když soubor už existuje"),
                            14.0,
                            p.text,
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(
                        self.combo(cx, 4, "existing", cur, &existing, control, |this, i| {
                            this.s.existing =
                                [Existing::Number, Existing::Replace, Existing::Skip][i];
                            Vec::new()
                        }),
                    ),
            ),
        );
        // one choice: everything, everything but the location, or nothing (TIFF gets none)
        let detail = if self.s.format.has_exif() && self.s.keep_exif && self.s.remove_gps {
            // only the GPS block goes: the serial numbers, the owner's name and the MakerNote stay
            tr(
                "Camera serial numbers stay",
                "Sériová čísla fotoaparátu zůstanou",
            )
        } else if self.s.format.has_exif() {
            tr("Date, camera, location", "Datum, fotoaparát, poloha")
        } else {
            tr("Not carried into TIFF", "Do TIFFu se nepřenášejí")
        };
        let metadata = [
            tr("Keep all", "Ponechat vše"),
            tr("Without location", "Bez polohy"),
            tr("Remove", "Odstranit"),
        ];
        let cur = match (self.s.keep_exif, self.s.remove_gps) {
            (false, _) => 2,
            (true, true) => 1,
            (true, false) => 0,
        };
        s = s.child(
            card(&p).child(
                row(36.0)
                    .child(ui::two_lines(&p, tr("Metadata", "Metadata"), detail))
                    .child(
                        self.combo(cx, 5, "metadata", cur, &metadata, control, |this, i| {
                            (this.s.keep_exif, this.s.remove_gps) =
                                [(true, false), (true, true), (false, false)][i];
                            Vec::new()
                        }),
                    ),
            ),
        );
        // while photos are converted the settings stay as they are
        div()
            .relative()
            .w_full()
            .child(s.when(busy, |d| d.opacity(0.5)))
            .when(busy, |d| {
                d.child(div().id("settings-busy").absolute().inset_0().occlude())
            })
    }

    /// The bottom: notes, the progress or what the last conversion saved, and the work on the right.
    fn footer(&self, cx: &Context<Self>) -> Div {
        let p = self.p;
        let mut f = div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .px(px(28.0))
            .pt(px(10.0))
            .pb(px(16.0));
        if self.no_codec {
            f = f
                .child(ui::info_bar(
                    &p,
                    Tone::Caution,
                    tr(
                        "Windows cannot read HEIC yet: it needs two free extensions from the Microsoft Store.",
                        "Windows zatím neumí číst HEIC: potřebuje dvě bezplatná rozšíření z Microsoft Storu.",
                    ),
                ))
                .child(
                    div()
                        .pt(px(6.0))
                        .pb(px(8.0))
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(
                            Btn::new(
                                "deps",
                                tr("Install the extensions…", "Nainstalovat rozšíření…"),
                            )
                            .icon(glyph::ADD)
                            .accent()
                            .render(&p, Self::on(cx, Action::ShowDeps)),
                        )
                        .child(
                            Btn::new("hide", tr("Hide", "Skrýt"))
                                .subtle()
                                .render(&p, Self::on(cx, Action::DismissCodec)),
                        ),
                );
        }
        // the progress, or what the last conversion saved
        if let Some(run) = &self.run {
            let t = tr("Converting {a} of {b}…", "Převádím {a} z {b}…")
                .replace("{a}", &(run.finished + 1).min(run.total).to_string())
                .replace("{b}", &run.total.to_string());
            f = f
                .child(text(t, 13.0, p.text))
                .child(div().h(px(4.0)))
                .child(ui::progress(
                    &p,
                    run.finished as f32 / run.total.max(1) as f32,
                ))
                .child(div().h(px(10.0)));
        } else {
            let done: Vec<&Done> = self
                .items
                .iter()
                .filter_map(|i| match &i.state {
                    State::Done(d) => Some(d),
                    _ => None,
                })
                .collect();
            if !done.is_empty() {
                let (a, b) = (
                    done.iter().map(|d| d.in_size).sum::<u64>(),
                    done.iter().map(|d| d.out_size).sum::<u64>(),
                );
                let less = 100.0 - b as f64 * 100.0 / a.max(1) as f64;
                // Czech: the verb agrees with the count ("Převedena 1 fotka", "Převedeny 3 fotky", "Převedeno 5 fotek")
                let t = tr("{n} converted · {a} → {b}", "{verb} {n} · {a} → {b}")
                    .replace(
                        "{verb}",
                        i18n::plural(done.len(), "Převedena", "Převedeny", "Převedeno"),
                    )
                    .replace("{n}", &count(done.len()))
                    .replace("{a}", &size_text(a))
                    .replace("{b}", &size_text(b));
                f = f.child(
                    div()
                        .pb(px(6.0))
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .child(text(t, 13.0, p.text))
                        .when(less >= 0.5, |d| {
                            d.child(ui::semibold(
                                format!("(−{})", percent(&format!("{less:.0}"))),
                                13.0,
                                p.success,
                            ))
                        }),
                );
            }
        }
        let mut buttons = div()
            .h(px(32.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .gap(px(8.0));
        if self.run.is_some() {
            buttons = buttons.child(
                Btn::new("stop", tr("Stop", "Zastavit"))
                    .icon(glyph::STOP)
                    .render(&p, Self::on(cx, Action::Stop)),
            );
        } else {
            if self.last_out.is_some() {
                buttons = buttons.child(
                    Btn::new("open", tr("Open folder", "Otevřít složku"))
                        .icon(glyph::OPEN_FOLDER)
                        .render(&p, Self::on(cx, Action::OpenOutput)),
                );
            }
            let pending = self.pending();
            let label = if pending > 0 {
                tr("Convert {n}", "Převést {n}").replace("{n}", &count_object(pending))
            } else {
                tr("Convert", "Převést").to_string()
            };
            buttons = buttons.child(
                Btn::new("convert", label)
                    .icon(glyph::CHECK)
                    .accent()
                    .enabled(pending > 0)
                    .render(&p, Self::on(cx, Action::Convert)),
            );
        }
        f.child(buttons)
    }

    /// The bottom of the crop editor: the shapes on the left, the size and the buttons on the right.
    fn crop_footer(&self, ed: &Editor, cx: &Context<Self>) -> Div {
        let p = self.p;
        let ready = !ed.loading() && ed.error.is_none();
        let mut shapes = div().flex().flex_row().items_center().gap(px(4.0));
        for r in Ratio::ALL {
            let b = Btn::new(SharedString::from(format!("ratio-{}", r.label())), r.label())
                .enabled(ready);
            let b = if ed.ratio == r { b.accent() } else { b };
            shapes = shapes.child(b.render(&p, Self::on(cx, Action::CropRatio(r))));
        }
        shapes = shapes.child(div().w(px(4.0))).child(
            Btn::new("turn", "")
                .icon(glyph::ROTATE)
                .enabled(ready && ed.ratio != Ratio::Free && ed.ratio != Ratio::R1x1)
                .tip(tr(
                    "Turn the shape (landscape / portrait)",
                    "Otočit tvar (na šířku / na výšku)",
                ))
                .render(&p, Self::on(cx, Action::CropTurn)),
        );
        if !ed.loading() {
            let (w, h) = ed.pixels();
            shapes = shapes
                .child(div().w(px(12.0)))
                .child(text(format!("{w} × {h} px"), 13.0, p.text2));
        }
        div()
            .w_full()
            .flex_none()
            .px(px(28.0))
            .pt(px(10.0))
            .pb(px(16.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(shapes)
            .child(div().flex_1())
            .child(
                Btn::new("whole", tr("Whole photo", "Celá fotka"))
                    .subtle()
                    .enabled(!ed.loading())
                    .render(&p, Self::on(cx, Action::CropReset)),
            )
            .child(
                Btn::new("cancel", tr("Cancel", "Zrušit"))
                    .render(&p, Self::on(cx, Action::CropClose)),
            )
            .child(
                Btn::new("done", tr("Done", "Hotovo"))
                    .icon(glyph::CHECK)
                    .accent()
                    .enabled(ed.error.is_none())
                    .render(&p, Self::on(cx, Action::CropApply(None))),
            )
    }

    /// The preview with the frame; the mouse moves the frame.
    fn crop_area(&self, ed: &Editor, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.p;
        div()
            .id("crop")
            .flex_1()
            .min_h_0()
            .mx(px(28.0))
            .bg(p.card)
            .border_1()
            .border_color(p.card_stroke)
            .rounded(px(ui::CARD_RADIUS))
            .overflow_hidden()
            .child(ed.view(&p))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this: &mut Self, e: &MouseDownEvent, _, cx| {
                    if let Some(ed) = &mut this.editor {
                        ed.press(e.position);
                        cx.notify();
                    }
                }),
            )
            .on_drag(FrameDrag, |_, _, _, cx| cx.new(|_| ui::NoGhost))
            .on_drag_move::<FrameDrag>(cx.listener(
                |this: &mut Self, e: &DragMoveEvent<FrameDrag>, _, cx| {
                    if let Some(ed) = &mut this.editor {
                        ed.dragged(e.event.position);
                        cx.notify();
                    }
                },
            ))
            .on_mouse_move(cx.listener(|this: &mut Self, e: &MouseMoveEvent, _, cx| {
                if let Some(ed) = &mut this.editor
                    && e.pressed_button.is_none()
                    && ed.hover(e.position)
                {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this: &mut Self, e: &MouseUpEvent, _, cx| {
                    if let Some(ed) = &mut this.editor {
                        ed.release();
                        ed.hover(e.position);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this: &mut Self, _: &MouseUpEvent, _, cx| {
                    if let Some(ed) = &mut this.editor {
                        ed.release();
                        cx.notify();
                    }
                }),
            )
    }

    /// "Photo extensions from Microsoft": as the page of the installer – what is missing, the links to the license
    /// terms, the acceptance, then Install.
    fn deps_dialog(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let m = self.deps?;
        let p = self.p;
        let mut body = div()
            .px(px(24.0))
            .pt(px(22.0))
            .pb(px(20.0))
            .flex()
            .flex_col()
            .child(ui::semibold(
                tr("Photo extensions from Microsoft", "Rozšíření fotek od Microsoftu"),
                20.0,
                p.text,
            ))
            .child(div().h(px(10.0)))
            .child(text(
                tr(
                    "HEIC photos are read by Windows itself, with two free extensions. Without them HeMiPix converts everything but HEIC. Missing on this PC:",
                    "Fotky HEIC čte samotný Windows pomocí dvou bezplatných rozšíření. Bez nich HeMiPix převede vše kromě HEIC. V tomto počítači chybí:",
                ),
                14.0,
                p.text,
            ))
            .child(div().h(px(12.0)));
        for (i, (name, link, missing)) in [
            ("HEIF Image Extensions", deps::HEIF_LICENSE, m.heif),
            ("HEVC Video Extensions", deps::HEVC_PAGE, m.hevc),
        ]
        .into_iter()
        .enumerate()
        {
            if !missing {
                continue;
            }
            body = body.child(
                div()
                    .pb(px(6.0))
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(ui::semibold(format!("•  {name}"), 14.0, p.text))
                    .child(
                        div()
                            .id(("license", i))
                            .cursor_pointer()
                            .underline()
                            .child(text(
                                tr("license terms", "licenční podmínky"),
                                14.0,
                                p.accent_text,
                            ))
                            .on_click(Self::on(cx, Action::Open(link.into()))),
                    ),
            );
        }
        if m.heif {
            // winget accepts the terms of its "msstore" source for the user, which send the region to Microsoft
            body = body.child(
                text(
                    tr(
                        "HEIF is installed by winget from the Microsoft Store (which receives your region).",
                        "HEIF nainstaluje winget z Microsoft Storu (ten dostane tvůj region).",
                    ),
                    13.0,
                    p.text2,
                )
                .pb(px(6.0)),
            );
        }
        body = body.child(div().h(px(8.0)));
        body = if self.deps_installing {
            body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(ui::spinner(&p, 16.0))
                    .child(text(
                        tr(
                            "Installing – if the Microsoft Store window opened, finish the installation there…",
                            "Instaluji – pokud se otevřelo okno Microsoft Storu, dokonči v něm instalaci…",
                        ),
                        13.0,
                        p.text2,
                    )),
            )
        } else {
            body.child(ui::checkbox(
                "accept",
                &p,
                self.deps_accept,
                tr(
                    "I accept the license terms and want them installed",
                    "Souhlasím s licenčními podmínkami a chci je nainstalovat",
                ),
                Self::on(cx, Action::ToggleAccept),
            ))
        };
        let close = if self.deps_installing {
            tr("Close", "Zavřít")
        } else {
            tr("Not now", "Teď ne")
        };
        Some(
            div()
                .id("smoke")
                .absolute()
                .inset_0()
                .bg(p.smoke)
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .id("dialog")
                        .w(px(480.0))
                        .max_w(relative(0.9))
                        .bg(p.dialog)
                        .border_1()
                        .border_color(p.card_stroke)
                        .rounded(px(ui::CONTROL_RADIUS))
                        .shadow_xl()
                        .flex()
                        .flex_col()
                        .child(body)
                        .child(
                            div()
                                .bg(p.dialog_foot)
                                .rounded_b(px(ui::CONTROL_RADIUS))
                                .p(px(24.0))
                                .flex()
                                .flex_row()
                                .gap(px(8.0))
                                .child(
                                    Btn::new("install", tr("Install", "Nainstalovat"))
                                        .accent()
                                        .enabled(self.deps_accept && !self.deps_installing)
                                        .render(&p, Self::on(cx, Action::InstallDeps))
                                        .flex_1(),
                                )
                                .child(
                                    Btn::new("not-now", close)
                                        .render(&p, Self::on(cx, Action::CloseDeps))
                                        .flex_1(),
                                ),
                        ),
                ),
        )
    }

    /// While files are dragged over the window: a frame in the accent color and "Drop the photos here".
    fn drop_overlay(&self) -> Div {
        let p = self.p;
        div()
            .absolute()
            .inset(px(14.0))
            .invisible()
            .drag_over::<ExternalPaths>(|s, _, _, _| s.visible())
            .rounded(px(ui::CARD_RADIUS))
            .bg(p.bg.alpha(0xF0))
            .border_2()
            .border_color(p.accent)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.0))
            .child(ui::glyph_el(glyph::PHOTO, 36.0, p.accent_text))
            .child(ui::semibold(
                tr("Drop the photos here", "Pusť fotky sem"),
                20.0,
                p.text,
            ))
    }

    fn act(&mut self, acts: Vec<Action>, window: &mut Window, cx: &mut Context<Self>) {
        for a in acts {
            match a {
                Action::SetLook(l) => {
                    if let Err(e) = l.save() {
                        self.save_failed(&e);
                    }
                    crate::i18n::set(l.language);
                    crate::i18n::write_shared(l.language);
                    self.look = l;
                    // the new colours at once, not after the next look at the theme
                    self.theme_checked = Instant::now()
                        .checked_sub(Duration::from_secs(5))
                        .unwrap_or_else(Instant::now);
                    self.follow_theme(cx);
                }
                Action::AddFiles => {
                    if let Some(f) = self.pick_files(window) {
                        self.add(f);
                    }
                }
                Action::AddFolder => {
                    if let Some(d) = self
                        .pick_folder(window, tr("Choose a folder with photos", "Vyber složku s fotkami"))
                    {
                        self.add(vec![d]);
                    }
                }
                Action::Remove(i) => {
                    if i < self.items.len() {
                        self.items.remove(i);
                    }
                }
                Action::Clear => {
                    self.items.clear();
                    self.last_out = None;
                }
                Action::Convert => self.start(),
                Action::Stop => {
                    if let Some(r) = &self.run {
                        r.stop.store(true, Ordering::Relaxed);
                    }
                }
                Action::PickOutput => {
                    if let Some(d) = self.pick_folder(window, tr(
                        "Choose the folder for the new files",
                        "Vyber složku pro nové soubory",
                    )) {
                        self.s.folder = Some(d);
                        self.s.output = Output::Folder;
                        self.save_settings();
                    }
                }
                Action::OpenOutput => {
                    if let Some(f) = self.last_out.clone() {
                        self.show_file(&f);
                    }
                }
                Action::ShowFile(f) => self.show_file(&f),
                Action::ToggleMenu => match crate::shell_menu::set(!self.menu_on) {
                    Ok(()) => {
                        self.menu_on = crate::shell_menu::is_on();
                        // Windows 11 shows it only under "Show more options" (its new menu has no place for it without a
                        // signed package) – unless the full menu of Windows 10 is on, offered below the switch
                        let text = match (self.menu_on, self.win11 && !self.classic_on) {
                            (true, true) => tr(
                                "HeMiPix is in the File Explorer menu of photos and folders, under “Show more options”. To see it at once, turn on “Full menu” below.",
                                "HeMiPix je v nabídce fotek a složek v Průzkumníkovi pod „Zobrazit další možnosti“. Aby byl vidět hned, zapni níže „Celá nabídka“.",
                            ),
                            (true, false) => tr(
                                "HeMiPix is in the File Explorer menu of photos and folders.",
                                "HeMiPix je v nabídce fotek a složek v Průzkumníkovi.",
                            ),
                            _ => tr(
                                "The item was removed from the File Explorer menu.",
                                "Položka byla z nabídky Průzkumníka souborů odebrána.",
                            ),
                        };
                        self.toast(text, Tone::Success);
                    }
                    Err(e) => self.toast(e, Tone::Critical),
                },
                Action::ToggleClassic => match crate::shell_menu::set_classic(!self.classic_on) {
                    Ok(()) => {
                        self.classic_on = crate::shell_menu::classic_is_on();
                        crate::log::write(if self.classic_on {
                            "Full context menu turned on"
                        } else {
                            "Full context menu turned off"
                        });
                        self.toast(
                            tr(
                                "It applies after the next sign-in.",
                                "Projeví se po dalším přihlášení.",
                            ),
                            Tone::Success,
                        );
                    }
                    Err(e) => self.toast(e, Tone::Critical),
                },
                Action::ToggleLogging => {
                    self.s.logging = !self.s.logging;
                    crate::log::set(self.s.logging);
                    self.save_settings();
                }
                Action::OpenLog => match crate::log::file().filter(|f| f.is_file()) {
                    Some(f) => self.open_target(&f.display().to_string()),
                    None => {
                        let t = tr(
                            "There is no log yet – turn on Logging and convert some photos.",
                            "Log zatím není – zapni Logování a převeď nějaké fotky.",
                        );
                        self.toast(t, Tone::Caution);
                    }
                },
                Action::OpenSettingsFolder => {
                    let r = crate::settings::dir()
                        .ok_or_else(|| std::io::Error::other("%AppData%"))
                        .and_then(|d| std::fs::create_dir_all(&d).map(|()| d))
                        .and_then(|d| {
                            std::process::Command::new(crate::deps::program("explorer.exe"))
                                .arg(d)
                                .spawn()
                                .map(drop)
                        });
                    if let Err(e) = r {
                        let t = tr(
                            "File Explorer could not be opened: {e}",
                            "Průzkumník souborů se nepodařilo otevřít: {e}",
                        );
                        self.toast(t.replace("{e}", &e.to_string()), Tone::Critical);
                    }
                }
                Action::About(on) => {
                    self.about = on;
                    self.dropdown = None;
                }
                Action::Dropdown(which) => self.dropdown = which,
                Action::ToggleAccept => self.deps_accept = !self.deps_accept,
                Action::Open(t) => self.open_target(&t),
                Action::Launcher => {
                    if let Err(e) = crate::launcher::open() {
                        let t = tr(
                            "HeMi Launcher could not be started: {e}",
                            "HeMi Launcher se nepodařilo spustit: {e}",
                        );
                        self.toast(t.replace("{e}", &e.to_string()), Tone::Critical);
                    }
                }
                Action::OpenLicences => {
                    let file = std::env::temp_dir().join("HeMiPix-ThirdPartyNotices.txt");
                    match std::fs::write(&file, include_str!("../assets/ThirdPartyNotices.txt")) {
                        Ok(()) => self.open_target(&file.display().to_string()),
                        Err(e) => self.toast(e.to_string(), Tone::Critical),
                    }
                }
                Action::DismissToast => self.toast = None,
                Action::DismissCodec => self.no_codec = false,
                Action::ShowDeps => {
                    self.deps = Some(Missing {
                        heif: true,
                        hevc: true,
                    });
                    self.check_deps();
                }
                Action::InstallDeps => {
                    if let Some(m) = self.deps {
                        self.deps_installing = true;
                        let tx = self.deps_tx.clone();
                        std::thread::spawn(move || {
                            deps::install(m);
                            // the Store installs in the background: looked again for two minutes
                            for _ in 0..24 {
                                let now = deps::check();
                                let _ = tx.send(now);
                                DIRTY.store(true, Ordering::Relaxed);
                                if !now.any() {
                                    break;
                                }
                                std::thread::sleep(Duration::from_secs(5));
                            }
                        });
                    }
                }
                Action::CloseDeps => {
                    self.deps = None;
                    self.deps_installing = false;
                }
                Action::Crop(i) => self.open_editor(i),
                Action::CropApply(next) => {
                    if let Some(ed) = self.editor.take()
                        && ed.error.is_none()
                        && !ed.loading()
                        && let Some(item) = self.items.get_mut(ed.idx)
                    {
                        let crop = ed.result();
                        if item.crop != crop {
                            item.crop = crop;
                            // a converted photo cropped anew waits to be converted again (into the same file)
                            if matches!(item.state, State::Done(_) | State::Skipped) {
                                item.state = State::Waiting;
                            }
                        }
                    }
                    if let Some(n) = next {
                        self.open_editor(n);
                    }
                }
                Action::CropClose => self.editor = None,
                Action::CropRatio(r) => {
                    if let Some(ed) = &mut self.editor {
                        ed.set_ratio(r);
                    }
                }
                Action::CropTurn => {
                    if let Some(ed) = &mut self.editor {
                        ed.turn();
                    }
                }
                Action::CropReset => {
                    if let Some(ed) = &mut self.editor {
                        ed.reset();
                    }
                }
            }
        }
        cx.notify();
    }
}

impl Render for HeMiPixApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.p;
        let header = div()
            .px(px(28.0))
            .pt(px(14.0))
            .pb(px(14.0))
            .child(self.header(cx));
        let mut root = div()
            .id("root")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .font_family(fonts().body)
            .text_color(p.text)
            .when(!theme::mica(), |d| d.bg(p.bg))
            .on_key_down(
                cx.listener(|this: &mut Self, e: &KeyDownEvent, window, cx| {
                    match e.keystroke.key.as_str() {
                        "escape" => {
                            if this.deps.is_some() && !this.deps_installing {
                                this.act(vec![Action::CloseDeps], window, cx);
                            } else if this.dropdown.is_some() {
                                this.act(vec![Action::Dropdown(None)], window, cx);
                            } else if this.editor.is_some() {
                                this.act(vec![Action::CropClose], window, cx);
                            } else if this.about {
                                this.act(vec![Action::About(false)], window, cx);
                            }
                        }
                        // the crop editor: Enter keeps the frame
                        "enter" if this.editor.is_some() && this.deps.is_none() => {
                            this.act(vec![Action::CropApply(None)], window, cx);
                        }
                        _ => {}
                    }
                }),
            )
            // photos dropped from File Explorer
            .on_drop(
                cx.listener(|this: &mut Self, paths: &ExternalPaths, window, cx| {
                    if this.run.is_none() && this.editor.is_none() {
                        this.add(paths.paths().to_vec());
                        window.activate_window();
                        cx.notify();
                    }
                }),
            )
            .child(header);
        if let Some(ed) = &self.editor {
            root = root
                .child(self.crop_area(ed, cx))
                .child(self.crop_footer(ed, cx));
        } else if self.about {
            // more than fits a small window: the settings scroll
            root = root.child(
                div()
                    .id("about")
                    .flex_1()
                    .min_h_0()
                    .px(px(28.0))
                    .overflow_y_scrollbar()
                    .child(self.about_page(cx).pb(px(24.0))),
            );
        } else {
            root = root
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_row()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .pl(px(28.0))
                                .pr(px(20.0))
                                .pb(px(4.0))
                                .child(self.list(cx)),
                        )
                        .child(
                            div()
                                .id("settings")
                                .flex_none()
                                .w(px(374.0))
                                .h_full()
                                .overflow_y_scrollbar()
                                .child(
                                    div()
                                        .flex_none()
                                        .w_full()
                                        .pl(px(8.0))
                                        .pr(px(28.0))
                                        .pb(px(8.0))
                                        .child(self.settings(window, cx)),
                                ),
                        ),
                )
                .child(self.footer(cx));
        }
        let toast = self.toast.as_ref().map(|t| {
            ui::toast(
                &p,
                t.tone,
                &t.text,
                64.0,
                Self::on(cx, Action::DismissToast),
            )
        });
        root.children(toast)
            .when(self.run.is_none() && self.editor.is_none(), |d| {
                d.child(self.drop_overlay())
            })
            .children(self.deps_dialog(cx))
    }
}

/// The window of Windows behind the GPUI window (for the title bar).
fn window_hwnd(window: &Window) -> isize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(w)) => w.hwnd.get(),
        _ => 0,
    }
}

/// The light or dark theme of the components (tooltips, the spinner, the scroll bars) with the palette.
fn apply_component_theme(p: &Palette, cx: &mut App) {
    use gpui_kit::component::theme::{Theme, ThemeMode};
    Theme::change(
        if p.light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        None,
        cx,
    );
}

/// Unused colors of the palette are still part of the look of the other HeMi apps.
#[allow(dead_code)]
fn _palette_colors(p: &Palette) -> [Color32; 2] {
    [p.info_bg, p.control_disabled]
}

// ---------------------------------------------------------------------- helpers

/// A path as a key for comparing (Windows does not mind the case).
fn key(p: &Path) -> String {
    p.display().to_string().to_lowercase()
}

/// The photos of a folder to convert, with its subfolders (not too deep, not hidden ones); the files that already are
/// of the chosen format are left out (also the results of an earlier run).
fn walk(dir: &Path, depth: u32, format: Format, out: &mut Vec<PathBuf>) {
    if depth > 8 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut list: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    list.sort();
    for p in list {
        // junctions and symbolic links are not followed: the same photos would come again under another path (on
        // Windows `is_symlink` is true for both – the name-surrogate reparse points – but not for OneDrive folders)
        let link = std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink());
        if p.is_dir() {
            if !link
                && !p
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            {
                walk(&p, depth + 1, format, out);
            }
        } else if convert::is_input(&p) && !format.is(&p) {
            out.push(p);
        }
    }
}
/// "1 photo" / "5 photos", "1 fotka" / "3 fotky" / "5 fotek".
fn count(n: usize) -> String {
    let word = if i18n::cz() {
        i18n::plural(n, "fotka", "fotky", "fotek")
    } else {
        i18n::plural(n, "photo", "photos", "photos")
    };
    format!("{n} {word}")
}

/// The same as the object of a verb ("Převést 1 fotku"); English does not change.
fn count_object(n: usize) -> String {
    let word = if i18n::cz() {
        i18n::plural(n, "fotku", "fotky", "fotek")
    } else {
        i18n::plural(n, "photo", "photos", "photos")
    };
    format!("{n} {word}")
}

/// A percentage: "42%" in English, "42 %" in Czech.
fn percent(v: &str) -> String {
    if i18n::cz() {
        format!("{v} %")
    } else {
        format!("{v}%")
    }
}

/// A file size as people read it: "820 kB", "3.4 MB" (Czech: "3,4 MB").
fn size_text(bytes: u64) -> String {
    let (v, unit) = if bytes >= 1_000_000_000 {
        (bytes as f64 / 1e9, "GB")
    } else if bytes >= 1_000_000 {
        (bytes as f64 / 1e6, "MB")
    } else {
        (bytes as f64 / 1e3, "kB")
    };
    let text = if unit == "kB" || v >= 100.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    };
    let text = if i18n::cz() {
        text.replace('.', ",")
    } else {
        text
    };
    format!("{text} {unit}")
}

/// File Explorer with the file selected.
fn show_in_explorer(file: &Path) -> std::io::Result<()> {
    std::process::Command::new(crate::deps::program("explorer.exe"))
        .arg(format!("/select,{}", file.display()))
        .spawn()
        .map(drop)
}
