mod favicon;
mod instance;
mod preferences;
mod quick;
#[cfg(target_os = "linux")]
mod screen_lock;
mod status;
#[cfg(target_os = "linux")]
mod tray;
use gpui::{prelude::*, *};
use gpui_component::{
    input::{Input, InputEvent, InputState},
    tooltip::Tooltip,
    ActiveTheme, Root,
};
use preferences::{
    Appearance, Preferences, TrayAppearance, TrayClick, WindowSize,
};
use rbw::{client::Client, protocol::Action, vault};
use std::{
    borrow::Cow,
    collections::HashSet,
    sync::mpsc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

const APP_NAME: &str = "Bitwarden";
struct Assets;
#[derive(Clone)]
struct WindowSlot {
    handle: AnyWindowHandle,
    view: WeakEntity<VaultApp>,
}
#[derive(Default)]
struct AppWindows {
    main: Option<WindowSlot>,
    quick: Option<WindowSlot>,
}
impl Global for AppWindows {}
#[derive(Default)]
struct QueryClipboard(Option<(Zeroizing<String>, Instant)>);
impl Global for QueryClipboard {}
impl QueryClipboard {
    fn clear(cx: &mut App) {
        if let Some((value, _)) = cx.global_mut::<Self>().0.take() {
            if cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref()
                == Some(value.as_str())
            {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    String::new(),
                ));
            }
        }
    }
}
#[cfg(target_os = "linux")]
struct TrayHost {
    handle: Option<ksni::blocking::Handle<tray::Tray>>,
    commands: mpsc::Receiver<tray::Command>,
    window_commands: Option<mpsc::Sender<tray::Command>>,
    quick_commands: Option<mpsc::Sender<tray::Command>>,
    startup_error: Option<String>,
}
#[cfg(target_os = "linux")]
impl Global for TrayHost {}
impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let bytes: &'static [u8] = match path {
            "icons/icon.svg" => include_bytes!("../assets/icon.svg"),
            "icons/minimize.svg" => include_bytes!("../assets/minimize.svg"),
            "icons/close.svg" => include_bytes!("../assets/close.svg"),
            "icons/vault.svg" => include_bytes!("../assets/vault.svg"),
            "icons/settings.svg" => include_bytes!("../assets/settings.svg"),
            "icons/appearance.svg" => {
                include_bytes!("../assets/appearance.svg")
            }
            "icons/sync.svg" => include_bytes!("../assets/sync.svg"),
            "icons/lock.svg" => include_bytes!("../assets/lock.svg"),
            "icons/folder.svg" => include_bytes!("../assets/folder.svg"),
            "icons/types.svg" => include_bytes!("../assets/types.svg"),
            "icons/login.svg" => include_bytes!("../assets/login.svg"),
            "icons/card.svg" => include_bytes!("../assets/card.svg"),
            "icons/identity.svg" => include_bytes!("../assets/identity.svg"),
            "icons/note.svg" => include_bytes!("../assets/note.svg"),
            "icons/ssh.svg" => include_bytes!("../assets/ssh.svg"),
            "icons/globe.svg" => include_bytes!("../assets/globe.svg"),
            "icons/copy.svg" => include_bytes!("../assets/copy.svg"),
            "icons/open.svg" => include_bytes!("../assets/open.svg"),
            "icons/back.svg" => include_bytes!("../assets/back.svg"),
            "icons/eye.svg" => include_bytes!("../assets/eye.svg"),
            "icons/eye-off.svg" => include_bytes!("../assets/eye-off.svg"),
            "icons/archive.svg" => include_bytes!("../assets/archive.svg"),
            "icons/trash.svg" => include_bytes!("../assets/trash.svg"),
            "icons/chevron-down.svg" => {
                include_bytes!("../assets/chevron-down.svg")
            }
            "icons/chevron-up.svg" => {
                include_bytes!("../assets/chevron-up.svg")
            }
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok([
            "icons/icon.svg",
            "icons/appearance.svg",
            "icons/minimize.svg",
            "icons/close.svg",
            "icons/vault.svg",
            "icons/settings.svg",
            "icons/sync.svg",
            "icons/lock.svg",
            "icons/folder.svg",
            "icons/types.svg",
            "icons/login.svg",
            "icons/card.svg",
            "icons/identity.svg",
            "icons/note.svg",
            "icons/ssh.svg",
            "icons/globe.svg",
            "icons/copy.svg",
            "icons/open.svg",
            "icons/back.svg",
            "icons/eye.svg",
            "icons/eye-off.svg",
            "icons/archive.svg",
            "icons/trash.svg",
            "icons/chevron-down.svg",
            "icons/chevron-up.svg",
        ]
        .into_iter()
        .filter(|asset| asset.starts_with(path))
        .map(Into::into)
        .collect())
    }
}
actions!(vault_gui, [Search, Back, LockVault, Refresh, QuickQuery]);
enum Message {
    Items(anyhow::Result<Vec<vault::Item>>),
    Details(anyhow::Result<vault::Details>),
    Status {
        configuration: status::Status,
        unlocked: bool,
    },
    Loading,
    Copy(anyhow::Result<Zeroizing<String>>),
    Lock(anyhow::Result<()>),
    Synced(anyhow::Result<()>),
}
struct VaultApp {
    favicon_revision: u64,
    quick: bool,
    quick_cursor: usize,
    quick_attempted: bool,
    quick_copying: bool,
    quick_height: f32,
    client: Client,
    tx: mpsc::Sender<(u64, Message)>,
    rx: mpsc::Receiver<(u64, Message)>,
    epoch: u64,
    unlocked: bool,
    configuration: status::Status,
    autoload: bool,
    busy: bool,
    activity: Option<status::Status>,
    polling: bool,
    last_poll: Instant,
    items: Vec<vault::Item>,
    filtered: Vec<usize>,
    selected: Option<usize>,
    details: Option<vault::Details>,
    revealed: HashSet<usize>,
    reveal_until: Option<Instant>,
    folder: Option<Zeroizing<String>>,
    kind: Option<&'static str>,
    folders_open: bool,
    types_open: bool,
    settings: bool,
    settings_config: Option<rbw::config::Config>,
    last_code_tick: Instant,
    appearance: Appearance,
    tray_appearance: TrayAppearance,
    tray_click: TrayClick,
    saved_window_size: Option<WindowSize>,
    pending_window_size: Option<(WindowSize, Instant)>,
    #[cfg(target_os = "linux")]
    tray: Option<ksni::blocking::Handle<tray::Tray>>,
    #[cfg(target_os = "linux")]
    tray_status: tray::Status,
    #[cfg(target_os = "linux")]
    tray_unlocked: bool,
    #[cfg(target_os = "linux")]
    tray_rx: mpsc::Receiver<tray::Command>,
    search: Entity<InputState>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    notice: String,
    clipboard: Option<(Zeroizing<String>, Instant)>,
    _subscription: Subscription,
}
impl VaultApp {
    fn item_icon(item: &vault::Item, size: f32, fallback: &'static str, cx: &mut App) -> AnyElement {
        let color = cx.theme().muted_foreground;
        let image = if item.kind() == "登录" && cx.global::<favicon::Cache>().settings.enabled {
            item.uris.iter().find_map(|uri| favicon::domain(uri))
                .and_then(|domain| cx.global_mut::<favicon::Cache>().image(&domain))
        } else {
            None
        };
        let fallback_icon = move || svg().path(fallback).size(px(size)).flex_shrink_0().text_color(color).into_any_element();
        match image {
            Some(image) => img(image).size(px(size)).flex_shrink_0()
                .with_loading(fallback_icon).with_fallback(fallback_icon).into_any_element(),
            None => fallback_icon(),
        }
    }

    fn confirm_quick(&mut self) {
        if !self.busy && !self.quick_copying && self.unlocked {
            if let Some(&index) = self.filtered.get(self.quick_cursor) {
                self.quick_copying = true;
                self.notice = "正在复制…".into();
                self.copy_password(index);
            }
        }
    }

    fn resize_quick(&mut self, window: &mut Window, cx: &mut App) {
        if !self.quick {
            return;
        }
        let ready = quick::ready(&self.search.read(cx).value());
        let message = !self.notice.is_empty()
            || (ready && (self.busy || self.filtered.is_empty()));
        let height = 64.
            + self.filtered.len().min(6) as f32 * 60.
            + if message { 32. } else { 0. };
        if height != self.quick_height {
            self.quick_height = height;
            Root::update(window, cx, |root, _, cx| {
                root.set_compact_height(height, cx)
            });
        }
    }

    fn render_quick(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let message = if !self.notice.is_empty() {
            self.notice.clone()
        } else if self.busy {
            "正在读取密码库…".into()
        } else if quick::ready(&self.search.read(cx).value())
            && self.filtered.is_empty()
        {
            "没有匹配的登录项目".into()
        } else {
            String::new()
        };
        div()
            .id("quick-query")
            .key_context("Vault")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(8.))
            .overflow_hidden()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "up" | "down" if !this.filtered.is_empty() => {
                        let count = this.filtered.len();
                        this.quick_cursor = if event.keystroke.key == "up" {
                            (this.quick_cursor + count - 1) % count
                        } else {
                            (this.quick_cursor + 1) % count
                        };
                        this.scroll.scroll_to_item(this.quick_cursor, ScrollStrategy::Top);
                    }
                    "escape" => {
                        this.clear_clipboard(cx);
                        window.remove_window();
                    }
                    _ => return,
                }
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &QuickQuery, window, cx| {
                let _ = this;
                open_vault_window(cx);
                window.remove_window();
            }))
            .child(
                div().h(px(64.)).flex_shrink_0().px_4().flex().items_center().gap_3()
                    .child(div().id("quick-open-vault").cursor_pointer()
                        .tooltip(|window, cx| Tooltip::new("打开密码库").build(window, cx))
                        .child(img("icons/icon.svg").size(px(32.)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            let _ = this;
                            open_vault_window(cx);
                            window.remove_window();
                        })))
                    .child(div().flex_1().min_w_0().child(Input::new(&self.search)))
                    .child(Self::item_action("quick-switch-full", "icons/open.svg", "切换完整界面", cx)
                        .on_click(cx.listener(|_, _, window, cx| {
                            open_vault_window(cx);
                            window.remove_window();
                        })))
            )
            .when(!self.filtered.is_empty(), |el| {
                el.child(uniform_list("quick-candidates", self.filtered.len(), cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    range.map(|row| {
                        let item = &this.items[this.filtered[row]];
                        div().id(row).h(px(60.)).w_full().px_4().flex().items_center().gap_3()
                            .when(row + 1 == this.filtered.len(), |el| el.rounded_b(px(8.)))
                            .border_t_1().border_color(cx.theme().border)
                            .when(row == this.quick_cursor, |el| el.bg(cx.theme().accent))
                            .hover(|style| style.bg(cx.theme().muted))
                            .cursor_pointer()
                            .child(Self::item_icon(item, 20., "icons/login.svg", cx))
                            .child(div().flex_1().min_w_0().flex().flex_col()
                                .child(div().truncate().text_sm().child(item.name.to_string()))
                                .child(div().truncate().text_xs().text_color(cx.theme().muted_foreground).child(item.username.to_string())))
                            .child(svg().path("icons/copy.svg").size(px(16.)).text_color(cx.theme().muted_foreground))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.quick_cursor = row;
                                this.confirm_quick();
                                cx.notify();
                            }))
                    }).collect()
                })).track_scroll(self.scroll.clone()).w_full().flex_1().min_h_0())
            })
            .when(!message.is_empty(), |el| el.child(div().h(px(32.)).flex_shrink_0().px_4().text_xs().truncate().text_color(cx.theme().muted_foreground).child(message)))
            .into_any_element()
    }

    fn new(window: &mut Window, cx: &mut Context<Self>, quick: bool) -> Self {
        let (preferences, mut startup_notice) =
            match Preferences::load(&Preferences::path()) {
                Ok(value) => (value, String::new()),
                Err(error) => (Preferences::default(), error.to_string()),
            };
        preferences.appearance.apply(window, cx);
        window.set_window_title(APP_NAME);
        let configuration = status::configuration();
        #[cfg(target_os = "linux")]
        let tray_status = configuration;
        #[cfg(target_os = "linux")]
        let (tray, tray_rx) = {
            let (tx, rx) = mpsc::channel();
            let host = cx.global_mut::<TrayHost>();
            if quick {
                host.quick_commands = Some(tx);
            } else {
                host.window_commands = Some(tx);
            }
            let handle = host.handle.clone();
            if let Some(error) = &host.startup_error {
                startup_notice = error.clone();
            }
            (handle, rx)
        };
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if quick {
                "搜索密码，输入至少两个字符"
            } else {
                "搜索名称、用户名或网站"
            })
        });
        let subscription =
            cx.subscribe_in(&search, window, |this, _, event, window, cx| {
                match event {
                    InputEvent::Change => {
                        this.filter(cx);
                        if this.quick {
                            this.notice.clear();
                            if quick::ready(&this.search.read(cx).value())
                                && !this.quick_attempted
                                && !this.busy
                            {
                                this.quick_attempted = true;
                                this.load(true, false);
                            }
                            this.resize_quick(window, cx);
                        }
                    }
                    InputEvent::PressEnter { .. } => {
                        if this.quick {
                            this.confirm_quick();
                        } else if let Some(&i) = this.filtered.first() {
                            this.open(i, window);
                        }
                    }
                    _ => {}
                }
                cx.notify();
            });
        let (tx, rx) = mpsc::channel();
        let focus = cx.focus_handle();
        window.focus(&focus);
        if quick {
            window.focus(&search.read(cx).focus_handle(cx));
        }
        cx.on_release(|this, cx| {
            this.clear_clipboard(cx);
            this.save_window_size();
        })
        .detach();
        cx.observe_window_bounds(window, |this, window, _| {
            if this.quick || window.is_maximized() || window.is_fullscreen()
                || matches!(window.window_decorations(), Decorations::Client { tiling } if tiling.is_tiled()) {
                return;
            }
            if let WindowBounds::Windowed(bounds) = window.window_bounds() {
                let size = WindowSize { width: bounds.size.width.into(), height: bounds.size.height.into() };
                if Some(size) == this.saved_window_size {
                    this.pending_window_size = None;
                } else if size.is_valid()
                    && this.pending_window_size.as_ref().is_none_or(|(pending, _)| *pending != size) {
                    this.pending_window_size = Some((size, Instant::now()));
                }
            }
        }).detach();
        cx.observe_window_appearance(window, |this, window, cx| {
            if let Ok(preferences) = Preferences::load(&Preferences::path()) {
                this.appearance = preferences.appearance;
                this.tray_appearance = preferences.tray_appearance;
            }
            this.appearance.apply(window, cx);
            #[cfg(target_os = "linux")]
            if let Some(tray) = &this.tray {
                tray::set_theme(
                    tray,
                    this.tray_appearance.is_dark(cx.theme().is_dark()),
                );
            }
            cx.notify();
        })
        .detach();
        cx.spawn_in(window, async move |view, cx| loop {
            Timer::after(Duration::from_millis(200)).await;
            if view
                .update_in(cx, |this, window, cx| this.tick(window, cx))
                .is_err()
            {
                break;
            }
        })
        .detach();
        Self {
            favicon_revision: 0,
            quick,
            quick_cursor: 0,
            quick_attempted: false,
            quick_copying: false,
            quick_height: 64.,
            client: Client::new(),
            tx,
            rx,
            epoch: 0,
            unlocked: false,
            configuration,
            autoload: !quick,
            busy: false,
            activity: None,
            polling: false,
            last_poll: Instant::now() - Duration::from_secs(2),
            items: vec![],
            filtered: vec![],
            selected: None,
            details: None,
            revealed: HashSet::new(),
            reveal_until: None,
            folder: None,
            kind: None,
            folders_open: false,
            types_open: false,
            settings: false,
            settings_config: None,
            last_code_tick: Instant::now(),
            appearance: preferences.appearance,
            tray_appearance: preferences.tray_appearance,
            tray_click: preferences.tray_click,
            saved_window_size: preferences.window_size,
            pending_window_size: None,
            #[cfg(target_os = "linux")]
            tray,
            #[cfg(target_os = "linux")]
            tray_status,
            #[cfg(target_os = "linux")]
            tray_unlocked: false,
            #[cfg(target_os = "linux")]
            tray_rx,
            search,
            focus,
            scroll: UniformListScrollHandle::new(),
            notice: startup_notice,
            clipboard: None,
            _subscription: subscription,
        }
    }
    fn save_window_size(&mut self) {
        if let Some((size, _)) = self.pending_window_size.take() {
            let result = (|| {
                let path = Preferences::path();
                let mut preferences = Preferences::load(&path)?;
                preferences.window_size = Some(size);
                preferences.save(&path)
            })();
            match result {
                Ok(()) => self.saved_window_size = Some(size),
                Err(error) => {
                    self.notice = format!("保存窗口大小失败：{error:#}")
                }
            }
        }
    }
    fn work(&self, job: impl FnOnce(Client) -> Message + Send + 'static) {
        let (tx, client, epoch) =
            (self.tx.clone(), self.client.clone(), self.epoch);
        std::thread::spawn(move || {
            let _ = tx.send((epoch, job(client)));
        });
    }
    fn update_tray_status(&mut self, unlocked: bool) {
        #[cfg(target_os = "linux")]
        {
            let status = status::Status::resolve(
                self.configuration,
                unlocked,
                self.activity,
            );
            if self.tray_status != status || self.tray_unlocked != unlocked {
                self.tray_status = status;
                self.tray_unlocked = unlocked;
                if let Some(tray) = &self.tray {
                    tray::set_status(tray, status, unlocked);
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = unlocked;
    }
    fn filter(&mut self, cx: &App) {
        let query = self.search.read(cx).value();
        if self.quick {
            self.filtered = quick::candidates(&self.items, &query);
            self.quick_cursor = 0;
            return;
        }
        self.filtered = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                item.matches(&query, self.folder.as_ref().map(|s| s.as_str()))
                    && self.kind.is_none_or(|kind| kind == item.kind())
            })
            .map(|(i, _)| i)
            .collect();
    }
    fn load(&mut self, unlock: bool, sync: bool) {
        if self.busy {
            return;
        }
        self.quick_copying = false;
        self.autoload = false;
        self.epoch += 1;
        self.busy = true;
        self.polling = false;
        self.activity = if unlock {
            None
        } else if sync {
            Some(status::Status::Syncing)
        } else {
            Some(status::Status::Loading)
        };
        self.update_tray_status(self.unlocked);
        self.notice = if unlock {
            "请在 pinentry 中解锁…"
        } else {
            "正在读取密码库…"
        }
        .into();
        let (tx, epoch) = (self.tx.clone(), self.epoch);
        self.work(move |client| {
            Message::Items((|| {
                if unlock {
                    client.unlock()?;
                }
                if sync {
                    client.simple(Action::Sync)?;
                }
                let _ = tx.send((epoch, Message::Loading));
                vault::load(&client)
            })())
        });
    }
    fn open(&mut self, i: usize, window: &mut Window) {
        if self.busy {
            return;
        }
        let entry = self.items[i].encrypted.clone();
        window.focus(&self.focus);
        self.epoch += 1;
        self.polling = false;
        self.busy = true;
        self.selected = Some(i);
        self.activity = Some(status::Status::Loading);
        self.update_tray_status(self.unlocked);
        self.details = None;
        self.revealed.clear();
        self.notice = "正在读取详情…".into();
        self.work(move |client| {
            Message::Details(vault::details(&client, &entry))
        });
    }
    fn back_to_list(&mut self) {
        if self.activity == Some(status::Status::Loading) {
            self.activity = None;
            self.update_tray_status(self.unlocked);
        }
        self.epoch += 1;
        self.polling = false;
        self.busy = false;
        self.selected = None;
        self.details = None;
        self.revealed.clear();
        self.reveal_until = None;
        self.notice.clear();
    }

    fn clear_clipboard(&mut self, cx: &mut App) {
        if let Some((value, _)) = self.clipboard.take() {
            if cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref()
                == Some(value.as_str())
            {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    String::new(),
                ));
            }
        }
    }
    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        QueryClipboard::clear(cx);
        self.quick_attempted = false;
        self.quick_copying = false;
        self.autoload = false;
        self.epoch += 1;
        self.unlocked = false;
        self.activity = None;
        self.update_tray_status(false);
        self.busy = false;
        self.polling = false;
        self.selected = None;
        self.details = None;
        self.items.clear();
        self.filtered.clear();
        self.folder = None;
        self.folders_open = false;
        self.types_open = false;
        self.revealed.clear();
        self.reveal_until = None;
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.clear_clipboard(cx);
    }
    fn copy(&mut self, value: Zeroizing<String>) {
        self.work(move |client| {
            Message::Copy((|| {
                anyhow::ensure!(client.is_unlocked()?, "密码库已锁定");
                Ok(value)
            })())
        });
    }
    fn copy_password(&mut self, index: usize) {
        let entry = self.items[index].encrypted.clone();
        self.work(move |client| {
            Message::Copy((|| {
                anyhow::ensure!(client.is_unlocked()?, "密码库已锁定");
                let rbw::db::EntryData::Login {
                    password: Some(ciphertext),
                    ..
                } = &entry.data
                else {
                    anyhow::bail!("此项目没有密码");
                };
                let value = client.decrypt(
                    ciphertext,
                    entry.key.as_deref(),
                    entry.org_id.as_deref(),
                )?;
                anyhow::ensure!(client.is_unlocked()?, "密码库已锁定");
                Ok(value)
            })())
        });
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let revision = cx.global_mut::<favicon::Cache>().poll();
        if self.favicon_revision != revision {
            self.favicon_revision = revision;
            cx.notify();
        }
        if self
            .pending_window_size
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() >= Duration::from_millis(700))
        {
            self.save_window_size();
        }
        #[cfg(target_os = "linux")]
        while let Ok(command) = self.tray_rx.try_recv() {
            match command {
                tray::Command::Toggle if window.is_window_active() => {
                    self.save_window_size();
                    self.clear_clipboard(cx);
                    window.remove_window();
                    return;
                }
                tray::Command::Show | tray::Command::Toggle => {
                    window.activate_window();
                    cx.activate(true);
                }
                tray::Command::QuickQuery => {
                    open_vault_window_mode(cx, true);
                }
                tray::Command::Sync => {
                    if self.unlocked {
                        self.load(false, true);
                    } else if !self.busy {
                        self.busy = true;
                        self.activity = Some(status::Status::Syncing);
                        self.update_tray_status(false);
                        self.work(|client| {
                            Message::Synced(
                                client.ensure_agent().and_then(|()| {
                                    client.simple(Action::Sync)
                                }),
                            )
                        });
                    }
                }
                tray::Command::SyncFinished(result) => match result {
                    Ok(()) if self.unlocked && !self.busy => {
                        self.load(false, false)
                    }
                    Ok(()) => {
                        self.activity = None;
                        self.update_tray_status(self.unlocked);
                        self.notice = "密码库已同步".into();
                    }
                    Err(error) => {
                        self.activity = status::failure(&error);
                        self.update_tray_status(self.unlocked);
                        self.notice = error;
                    }
                },
                tray::Command::Lock => {
                    self.clear(window, cx);
                    self.busy = true;
                    self.work(|client| {
                        Message::Lock(client.simple(Action::Lock))
                    });
                }
                tray::Command::Quit => {
                    self.save_window_size();
                    self.clear(window, cx);
                    if let Some(tray) = self.tray.take() {
                        let _ = tray.shutdown();
                    }
                    cx.quit();
                    return;
                }
            }
            cx.notify();
        }
        while let Ok((epoch, message)) = self.rx.try_recv() {
            if epoch != self.epoch {
                continue;
            }
            match message {
                Message::Status {
                    configuration,
                    unlocked,
                } => {
                    self.polling = false;
                    if !unlocked {
                        QueryClipboard::clear(cx);
                    }
                    self.configuration = configuration;
                    if !self.busy {
                        self.activity = None;
                    }
                    self.update_tray_status(unlocked);
                    if unlocked && self.autoload && !self.busy {
                        self.load(false, false);
                        cx.notify();
                    }
                    if !unlocked && self.unlocked {
                        self.clear(window, cx);
                        self.notice.clear();
                        cx.notify();
                    }
                    continue;
                }
                Message::Loading => {
                    self.activity = Some(status::Status::Loading);
                    self.update_tray_status(self.unlocked);
                }
                Message::Synced(result) => {
                    self.busy = false;
                    self.activity = None;
                    self.update_tray_status(self.unlocked);
                    self.notice = match result {
                        Ok(()) => "密码库已同步".into(),
                        Err(error) => format!("{error:#}"),
                    };
                    self.last_poll = Instant::now() - Duration::from_secs(2);
                }
                Message::Items(result) => {
                    self.busy = false;
                    self.activity = None;
                    self.last_poll = Instant::now() - Duration::from_secs(2);
                    match result {
                        Ok(items) => {
                            self.items = items;
                            self.unlocked = true;
                            self.configuration = status::Status::Locked;
                            self.update_tray_status(true);
                            self.selected = None;
                            self.details = None;
                            self.notice.clear();
                            self.filter(cx);
                        }
                        Err(error) => {
                            if !self.unlocked {
                                self.clear(window, cx);
                            }
                            self.activity =
                                status::failure(&format!("{error:#}"));
                            self.update_tray_status(self.unlocked);
                            self.notice = format!("{error:#}");
                        }
                    }
                }
                Message::Details(result) => {
                    self.busy = false;
                    self.activity = result.as_ref().err().and_then(|error| {
                        status::failure(&format!("{error:#}"))
                    });
                    self.update_tray_status(self.unlocked);
                    match result {
                        Ok(details) => {
                            self.details = Some(details);
                            self.notice.clear();
                        }
                        Err(error) => {
                            self.activity =
                                status::failure(&format!("{error:#}"));
                            self.notice = format!("{error:#}");
                        }
                    }
                }
                Message::Copy(result) => {
                    self.quick_copying = false;
                    match result {
                        Ok(value) if self.unlocked => {
                            self.activity = None;
                            self.update_tray_status(true);
                            if self.quick {
                                QueryClipboard::clear(cx);
                            }
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                value.to_string(),
                            ));
                            self.clipboard = Some((value, Instant::now()));
                            if self.quick {
                                // Retain cleanup ownership after this window is destroyed.
                                cx.global_mut::<QueryClipboard>().0 =
                                    self.clipboard.take();
                                window.remove_window();
                                return;
                            }
                            self.notice = "已复制，30 秒后清除剪贴板".into();
                        }
                        Err(error) => {
                            self.clear(window, cx);
                            self.activity =
                                status::failure(&format!("{error:#}"));
                            self.update_tray_status(false);
                            self.notice = error.to_string();
                            self.last_poll =
                                Instant::now() - Duration::from_secs(2);
                        }
                        _ => {}
                    }
                }
                Message::Lock(result) => {
                    self.busy = false;
                    self.activity = result.as_ref().err().and_then(|error| {
                        status::failure(&format!("{error:#}"))
                    });
                    self.update_tray_status(self.unlocked);
                    self.notice = result
                        .err()
                        .map(|e| e.to_string())
                        .unwrap_or_default();
                    self.last_poll = Instant::now() - Duration::from_secs(2);
                }
            }
            cx.notify();
        }
        self.resize_quick(window, cx);
        if self
            .clipboard
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(30))
        {
            self.clear_clipboard(cx);
        }
        if self.reveal_until.is_some_and(|at| at <= Instant::now()) {
            self.revealed.clear();
            self.reveal_until = None;
            cx.notify();
        }
        if (!self.busy || self.unlocked)
            && !self.polling
            && self.last_poll.elapsed() >= Duration::from_secs(1)
        {
            self.last_poll = Instant::now();
            self.polling = true;
            self.work(|client| Message::Status {
                configuration: status::configuration(),
                unlocked: client.is_unlocked().unwrap_or(false),
            });
        }
        if !self.settings
            && self
                .details
                .as_ref()
                .is_some_and(|details| details.totp.is_some())
            && self.last_code_tick.elapsed() >= Duration::from_secs(1)
        {
            self.last_code_tick = Instant::now();
            cx.notify();
        }
    }
    fn control(
        label: impl Into<SharedString>,
        id: impl Into<ElementId>,
        cx: &App,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .px_3()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .hover(|style| style.bg(cx.theme().muted))
            .child(label.into())
    }

    fn kind_icon(kind: Option<&str>) -> &'static str {
        match kind {
            Some("登录") => "icons/login.svg",
            Some("银行卡") => "icons/card.svg",
            Some("身份") => "icons/identity.svg",
            Some("安全笔记") => "icons/note.svg",
            Some("SSH 密钥") => "icons/ssh.svg",
            _ => "icons/types.svg",
        }
    }

    fn filter_control(
        label: String,
        icon: &'static str,
        id: &'static str,
        expanded: bool,
        cx: &App,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .flex_1()
            .min_w_0()
            .h(px(40.))
            .px_3()
            .flex()
            .items_center()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .cursor_pointer()
            .text_sm()
            .text_color(if expanded {
                cx.theme().primary
            } else {
                cx.theme().foreground
            })
            .when(expanded, |el| {
                el.bg(cx.theme().accent).border_color(cx.theme().primary)
            })
            .hover(|style| style.bg(cx.theme().muted))
            .child(svg().path(icon).size(px(18.)).flex_shrink_0().text_color(
                if expanded {
                    cx.theme().primary
                } else {
                    cx.theme().foreground
                },
            ))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(
                svg()
                    .path(if expanded {
                        "icons/chevron-up.svg"
                    } else {
                        "icons/chevron-down.svg"
                    })
                    .size(px(16.))
                    .flex_shrink_0()
                    .text_color(if expanded {
                        cx.theme().primary
                    } else {
                        cx.theme().muted_foreground
                    }),
            )
    }

    fn filter_option(
        label: String,
        icon: &'static str,
        id: impl Into<ElementId>,
        selected: bool,
        cx: &App,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .w_full()
            .h(px(42.))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .rounded_lg()
            .cursor_pointer()
            .text_sm()
            .when(selected, |el| {
                el.bg(cx.theme().accent).text_color(cx.theme().primary)
            })
            .hover(|style| style.bg(cx.theme().muted))
            .child(svg().path(icon).size(px(18.)).flex_shrink_0().text_color(
                if selected {
                    cx.theme().primary
                } else {
                    cx.theme().muted_foreground
                },
            ))
            .child(div().min_w_0().truncate().child(label))
    }

    fn item_action(
        id: impl Into<ElementId>,
        icon: &'static str,
        tooltip: &'static str,
        cx: &App,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .group("item-action")
            .size(px(30.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .hover(|style| {
                style.bg(cx.theme().accent).text_color(cx.theme().primary)
            })
            .tooltip(move |window, cx| {
                Tooltip::new(tooltip).build(window, cx)
            })
            .child(
                svg()
                    .path(icon)
                    .size(px(20.))
                    .text_color(cx.theme().foreground)
                    .group_hover("item-action", |style| {
                        style.text_color(cx.theme().primary)
                    }),
            )
    }

    fn header_control(
        label: &'static str,
        icon: &'static str,
        id: &'static str,
        disabled: bool,
        cx: &App,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .group("header-control")
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1p5()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .text_sm()
            .text_color(if disabled {
                cx.theme().muted_foreground
            } else {
                cx.theme().foreground
            })
            .when(disabled, |el| el.cursor_not_allowed().bg(cx.theme().muted))
            .when(!disabled, |el| {
                el.cursor_pointer().hover(|style| {
                    style.bg(cx.theme().accent).text_color(cx.theme().primary)
                })
            })
            .child(
                svg()
                    .path(icon)
                    .size(px(16.))
                    .text_color(if disabled {
                        cx.theme().muted_foreground
                    } else {
                        cx.theme().foreground
                    })
                    .when(!disabled, |el| {
                        el.group_hover("header-control", |style| {
                            style.text_color(cx.theme().primary)
                        })
                    }),
            )
            .child(label)
    }

    fn settings_row(
        title: &'static str,
        description: impl Into<SharedString>,
        value: impl Into<SharedString>,
        cx: &App,
    ) -> Div {
        let description = description.into();
        if description.is_empty() {
            return div()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .py_3()
                .child(
                    div()
                        .w(px(64.))
                        .flex_shrink_0()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child(title),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_right()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(value.into()),
                );
        }
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .py_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .when(!description.is_empty(), |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(description),
                        )
                    }),
            )
            .child(
                div()
                    .max_w(px(145.))
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(value.into()),
            )
    }

    fn settings_card(
        title: &'static str,
        icon: &'static str,
        cx: &App,
    ) -> Div {
        div()
            .flex_shrink_0()
            .rounded_xl()
            .border_1()
            .border_color(cx.theme().border)
            .px_4()
            .py_2()
            .flex()
            .flex_col()
            .child(
                div()
                    .py_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        svg()
                            .path(icon)
                            .size(px(18.))
                            .text_color(cx.theme().primary),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    ),
            )
    }

    fn bottom_tab(
        label: &'static str,
        icon: &'static str,
        id: &'static str,
        selected: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let foreground = if selected {
            cx.theme().primary
        } else {
            cx.theme().muted_foreground
        };
        div()
            .id(id)
            .flex_1()
            .h(px(44.))
            .flex()
            .items_center()
            .justify_center()
            .gap_2()
            .rounded_lg()
            .cursor_pointer()
            .text_color(foreground)
            .when(selected, |el| el.bg(cx.theme().accent))
            .hover(|style| style.bg(cx.theme().muted))
            .child(svg().path(icon).size(px(20.)).text_color(foreground))
            .child(
                div().text_sm().font_weight(FontWeight::MEDIUM).child(label),
            )
    }
}
impl Render for VaultApp {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if self.quick {
            return self.render_quick(cx);
        }
        let detail_page =
            self.unlocked && !self.settings && self.selected.is_some();
        let mut body =
            div().flex_1().min_h_0().flex().flex_col().gap_3().p_3();
        if self.settings {
            let config = &self.settings_config;
            let email = config
                .as_ref()
                .and_then(|c| c.email.as_deref())
                .unwrap_or("未配置账户")
                .to_owned();
            let server = config
                .as_ref()
                .and_then(|c| c.base_url.as_deref())
                .unwrap_or("默认服务器")
                .to_owned();
            let profile = std::env::var("RBW_PROFILE")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "默认".into());
            let timeout = config
                .as_ref()
                .map(|c| format!("{} 秒", c.lock_timeout))
                .unwrap_or_else(|| "未读取".into());
            let interval = config
                .as_ref()
                .map(|c| {
                    if c.sync_interval == 0 {
                        "已禁用".into()
                    } else {
                        format!("{} 秒", c.sync_interval)
                    }
                })
                .unwrap_or_else(|| "未读取".into());
            let pinentry = config
                .as_ref()
                .map(|c| c.pinentry.clone())
                .unwrap_or_else(|| "未读取".into());
            body = body
                .child(div().flex().flex_col().gap_1()
                    .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child("设置"))
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child("账户信息与应用安全策略")))
                .child(div().id("settings-content").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap_3()
                    .child(div().flex_shrink_0().rounded_xl().border_1().border_color(cx.theme().border).px_4().py_2().flex().flex_col()
                        .child(div().py_3().flex().items_center().gap_3()
                            .child(div().size(px(40.)).rounded_full().bg(cx.theme().accent).flex().items_center().justify_center()
                                .child(svg().path("icons/identity.svg").size(px(24.)).text_color(cx.theme().primary)))
                            .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                                .child(div().text_sm().truncate().child(email))
                                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(if self.unlocked { "密码库已解锁" } else { "密码库已锁定" }))))
                        .child(Self::settings_row("服务器", "", server, cx))
                        .child(Self::settings_row("配置档案", "", profile, cx)))
                    .child(Self::settings_card("外观", "icons/appearance.svg", cx)
                        .child(div().pt_2().text_sm().font_weight(FontWeight::MEDIUM).child("界面外观"))
                        .child(div().flex().gap_2().py_2().children(
                            [("跟随系统", Appearance::System), ("浅色", Appearance::Light), ("深色", Appearance::Dark)]
                                .into_iter().enumerate().map(|(i, (label, appearance))| {
                                    Self::control(label, ("appearance", i), cx).flex_1().text_center().text_sm()
                                        .when(self.appearance == appearance, |el| el.bg(cx.theme().accent).text_color(cx.theme().primary).border_color(cx.theme().primary))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let result = (|| {
                                                let path = Preferences::path();
                                                let mut preferences = Preferences::load(&path)?;
                                                preferences.appearance = appearance;
                                                preferences.save(&path)
                                            })();
                                            match result {
                                                Ok(()) => {
                                                    this.appearance = appearance;
                                                    appearance.apply(window, cx);
                                                    #[cfg(target_os = "linux")]
                                                    if let Some(tray) = &this.tray {
                                                        tray::set_theme(tray, this.tray_appearance.is_dark(cx.theme().is_dark()));
                                                    }
                                                    this.notice.clear();
                                                }
                                                Err(error) => this.notice = format!("保存主题失败：{error:#}"),
                                            }
                                            cx.notify();
                                        }))
                                })
                        ))
                        .child(div().mt_2().pt_3().border_t_1().border_color(cx.theme().border).text_sm().font_weight(FontWeight::MEDIUM).child("托盘图标"))
                        .child(div().flex().gap_2().py_2().children(
                            [("跟随外观", TrayAppearance::FollowAppearance), ("浅色", TrayAppearance::Light), ("深色", TrayAppearance::Dark)]
                                .into_iter().enumerate().map(|(i, (label, appearance))| {
                                    Self::control(label, ("tray-appearance", i), cx).flex_1().text_center().text_sm()
                                        .when(self.tray_appearance == appearance, |el| el.bg(cx.theme().accent).text_color(cx.theme().primary).border_color(cx.theme().primary))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let result = (|| {
                                                let path = Preferences::path();
                                                let mut preferences = Preferences::load(&path)?;
                                                preferences.tray_appearance = appearance;
                                                preferences.save(&path)
                                            })();
                                            match result {
                                                Ok(()) => {
                                                    this.tray_appearance = appearance;
                                                    #[cfg(target_os = "linux")]
                                                    if let Some(tray) = &this.tray {
                                                        tray::set_theme(tray, appearance.is_dark(cx.theme().is_dark()));
                                                    }
                                                    this.notice.clear();
                                                }
                                                Err(error) => this.notice = format!("保存托盘外观失败：{error:#}"),
                                            }
                                            cx.notify();
                                        }))
                                })
                        )))
                    .child(Self::settings_card("托盘点击行为", "icons/open.svg", cx)
                        .child(div().flex().gap_2().py_2().children(
                            [("主窗口", TrayClick::MainWindow), ("密码查询", TrayClick::PasswordQuery)]
                                .into_iter().enumerate().map(|(i, (label, behavior))| {
                                    Self::control(label, ("tray-click", i), cx).flex_1().text_center().text_sm()
                                        .when(self.tray_click == behavior, |el| el.bg(cx.theme().accent).text_color(cx.theme().primary).border_color(cx.theme().primary))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let result = (|| {
                                                let path = Preferences::path();
                                                let mut preferences = Preferences::load(&path)?;
                                                preferences.tray_click = behavior;
                                                preferences.save(&path)
                                            })();
                                            match result {
                                                Ok(()) => { this.tray_click = behavior; this.notice.clear(); }
                                                Err(error) => this.notice = format!("保存托盘点击行为失败：{error:#}"),
                                            }
                                            cx.notify();
                                        }))
                                })
                        )))
                    .child(Self::settings_card("网站图标", "icons/globe.svg", cx)
                        .child(div().text_sm().text_color(cx.theme().muted_foreground)
                            .child("向图标服务发送登录网站的域名，以获取网站图标"))
                        .child(div().flex().gap_2().py_2().children(
                            [("开启", true), ("关闭", false)].into_iter().enumerate().map(|(i, (label, enabled))| {
                                Self::control(label, ("favicons", i), cx).flex_1().text_center().text_sm()
                                    .when(cx.global::<favicon::Cache>().settings.enabled == enabled, |el| el.bg(cx.theme().accent).text_color(cx.theme().primary).border_color(cx.theme().primary))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let result = (|| {
                                            let path = Preferences::path();
                                            let mut preferences = Preferences::load(&path)?;
                                            preferences.favicons.enabled = enabled;
                                            preferences.save(&path)
                                        })();
                                        match result {
                                            Ok(()) => { cx.global_mut::<favicon::Cache>().set_enabled(enabled); this.notice.clear(); }
                                            Err(error) => this.notice = format!("保存网站图标设置失败：{error:#}"),
                                        }
                                        cx.notify();
                                    }))
                            })
                        ))
                        .child(Self::settings_row("图标服务", "", cx.global::<favicon::Cache>().settings.server.clone(), cx)))
                    .child(Self::settings_card("安全", "icons/lock.svg", cx)
                        .child(Self::settings_row("自动锁定", "由 agent 的空闲计时控制", timeout, cx))
                        .child(Self::settings_row("清除剪贴板", "仅清除本应用复制且未被替换的内容", "30 秒后", cx))
                        .child(Self::settings_row("隐藏密码", "显示的敏感字段自动重新隐藏", "30 秒后", cx))
                        .child(Self::settings_row("解锁提示程序", "PIN 与主密码均通过 pinentry 输入", pinentry, cx)))
                    .child(Self::settings_card("同步", "icons/sync.svg", cx)
                        .child(Self::settings_row("自动同步间隔", "由 agent 在后台执行", interval, cx))
                        .child(Self::settings_row("手动同步", "在密码库页点击顶部同步按钮", "同步后刷新", cx)))
                    .child(Self::settings_card("关于", "icons/vault.svg", cx)
                        .child(Self::settings_row("应用版本", "基于 GPUI 的非官方桌面客户端", env!("CARGO_PKG_VERSION"), cx))
                        .child(Self::settings_row("密码库访问", "支持浏览、搜索与复制", "只读模式", cx)))
                    .child(div().p_3().rounded_lg().bg(cx.theme().muted).text_xs().text_color(cx.theme().muted_foreground)
                        .child("主题偏好可在本页调整并保存。账户、PIN、锁定与同步间隔请使用 rbw 命令修改；界面不会改写 agent 配置或重启 agent。"))
                );
        } else if !self.unlocked {
            body = body
                .justify_center()
                .items_center()
                .child(div().text_2xl().child("密码库已锁定"))
                .child("使用 PIN 或主密码解锁")
                .child(
                    Self::control(
                        if self.busy {
                            "等待解锁…"
                        } else {
                            "解锁"
                        },
                        "unlock",
                        cx,
                    )
                    .on_click(cx.listener(
                        |this, _, _, cx| {
                            this.load(true, false);
                            cx.notify();
                        },
                    )),
                );
        } else if let Some(index) = self.selected {
            let item = &self.items[index];
            let mut fields = div()
                .id("details")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_4()
                .child(
                    div()
                        .p_4()
                        .rounded_xl()
                        .border_1()
                        .border_color(cx.theme().border)
                        .flex()
                        .flex_col()
                        .gap_4()
                        .flex_shrink_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    Self::item_icon(item, 36., if item.kind() == "登录" {
                                            "icons/globe.svg"
                                        } else {
                                            Self::kind_icon(Some(item.kind()))
                                        }, cx),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_xl()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(item.name.to_string()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_sm()
                                .child(
                                    svg()
                                        .path("icons/folder.svg")
                                        .size(px(18.))
                                        .flex_shrink_0()
                                        .text_color(cx.theme().foreground),
                                )
                                .child(if item.folder.is_empty() {
                                    "无文件夹".into()
                                } else {
                                    item.folder.to_string()
                                }),
                        ),
                );
            if let Some(details) = &self.details {
                fields = fields.child(div().text_sm().child(
                    if item.kind() == "登录" {
                        "登录凭据"
                    } else {
                        "项目信息"
                    },
                ));
                let mut credentials = div()
                    .rounded_xl()
                    .border_1()
                    .border_color(cx.theme().border)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_5()
                    .flex_shrink_0();
                for (i, field) in details.fields.iter().enumerate() {
                    let shown = !field.secret || self.revealed.contains(&i);
                    let value = if shown {
                        field.value.to_string()
                    } else {
                        "••••••••••••".into()
                    };
                    let mut actions = div().flex().gap_2().child(
                        Self::item_action(
                            ("copy", i),
                            "icons/copy.svg",
                            "复制字段",
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _, _, _| {
                                if let Some(details) = &this.details {
                                    this.copy(
                                        details.fields[i].value.clone(),
                                    );
                                }
                            },
                        )),
                    );
                    if field.secret {
                        actions = actions.child(
                            Self::item_action(
                                ("reveal", i),
                                if shown {
                                    "icons/eye-off.svg"
                                } else {
                                    "icons/eye.svg"
                                },
                                if shown { "隐藏" } else { "显示" },
                                cx,
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| {
                                    if !this.revealed.remove(&i) {
                                        this.revealed.insert(i);
                                    }
                                    this.reveal_until = Some(
                                        Instant::now()
                                            + Duration::from_secs(30),
                                    );
                                    cx.notify();
                                }),
                            ),
                        );
                    }
                    credentials = credentials.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(field.label.to_string()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div().flex_1().min_w_0().child(value),
                                    )
                                    .child(actions.flex_shrink_0()),
                            ),
                    );
                }
                if !details.fields.is_empty() {
                    fields = fields.child(credentials);
                }
                if let Some(seed) = &details.totp {
                    let now = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs();
                    match rbw::totp::generate(seed, now) {
                        Ok(code) => {
                            fields = fields.child(div().p_3().flex().flex_col().gap_2()
                            .child("验证码 (TOTP)").child(div().text_2xl().child(code.value.to_string()))
                            .child(format!("{} 秒后刷新", code.remaining))
                            .child(Self::control("复制验证码", "copy-totp", cx).on_click(cx.listener(|this, _, _, _| {
                                if let Some(seed) = this.details.as_ref().and_then(|d| d.totp.as_ref()) {
                                    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
                                    if let Ok(code) = rbw::totp::generate(seed, now) { this.copy(code.value); }
                                }
                            }))));
                        }
                        Err(_) => {
                            fields = fields
                                .child("无法生成验证码：不支持的 TOTP 配置");
                        }
                    }
                }
            }
            body = body.child(fields);
        } else {
            body = body.child(Input::new(&self.search));
            let mut filters = div()
                .relative()
                .flex()
                .gap_3()
                .flex_shrink_0()
                .child(
                    Self::filter_control(
                        self.folder
                            .as_ref()
                            .map(|s| {
                                if s.is_empty() {
                                    "无文件夹的项目".into()
                                } else {
                                    s.to_string()
                                }
                            })
                            .unwrap_or_else(|| "文件夹".into()),
                        "icons/folder.svg",
                        "folders",
                        self.folders_open,
                        cx,
                    )
                    .on_click(cx.listener(
                        |this, _, _, cx| {
                            this.folders_open = true;
                            this.types_open = false;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    Self::filter_control(
                        self.kind.unwrap_or("类型").into(),
                        Self::kind_icon(self.kind),
                        "types",
                        self.types_open,
                        cx,
                    )
                    .on_click(cx.listener(
                        |this, _, _, cx| {
                            this.types_open = true;
                            this.folders_open = false;
                            cx.notify();
                        },
                    )),
                );
            if self.folders_open || self.types_open {
                let mut choices = div()
                    .id("filter-choices")
                    .w(px(230.))
                    .max_h(px(280.))
                    .overflow_y_scroll()
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .bg(cx.theme().popover)
                    .text_color(cx.theme().popover_foreground)
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded_xl()
                    .shadow_lg()
                    .occlude()
                    .on_mouse_down_out(cx.listener(
                        |this, _: &MouseDownEvent, _, cx| {
                            this.folders_open = false;
                            this.types_open = false;
                            cx.notify();
                        },
                    ));
                if self.folders_open {
                    let mut folders: Vec<String> = self
                        .items
                        .iter()
                        .map(|i| i.folder.to_string())
                        .collect();
                    folders.sort();
                    folders.dedup();
                    for (i, folder) in std::iter::once(None)
                        .chain(folders.into_iter().map(Some))
                        .enumerate()
                    {
                        let label = folder
                            .as_deref()
                            .map(|s| {
                                if s.is_empty() {
                                    "无文件夹的项目"
                                } else {
                                    s
                                }
                            })
                            .unwrap_or("所有文件夹")
                            .to_owned();
                        choices = choices.child(
                            Self::filter_option(
                                label,
                                "icons/folder.svg",
                                ("folder", i),
                                self.folder.as_deref().map(|s| s.as_str())
                                    == folder.as_deref(),
                                cx,
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.folder =
                                        folder.clone().map(Zeroizing::new);
                                    this.folders_open = false;
                                    this.filter(cx);
                                    cx.notify();
                                }),
                            ),
                        );
                    }
                } else {
                    for (i, kind) in [
                        None,
                        Some("登录"),
                        Some("银行卡"),
                        Some("身份"),
                        Some("安全笔记"),
                        Some("SSH 密钥"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        choices = choices.child(
                            Self::filter_option(
                                kind.unwrap_or("所有类型").into(),
                                Self::kind_icon(kind),
                                ("kind", i),
                                self.kind == kind,
                                cx,
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.kind = kind;
                                    this.types_open = false;
                                    this.filter(cx);
                                    cx.notify();
                                }),
                            ),
                        );
                    }
                }
                filters = filters.child(
                    deferred(
                        div()
                            .absolute()
                            .top(px(46.))
                            .when(self.folders_open, |el| el.left_0())
                            .when(self.types_open, |el| el.right_0())
                            .child(choices),
                    )
                    .with_priority(1),
                );
            }
            body = body.child(filters);
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_sm()
                    .child(
                        if self.kind.is_some()
                            || self.folder.is_some()
                            || !self.search.read(cx).value().is_empty()
                        {
                            "筛选结果"
                        } else {
                            "所有项目"
                        },
                    )
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.filtered.len().to_string()),
                    ),
            );
            if self.filtered.is_empty() {
                body = body.child("没有匹配的项目");
            } else {
                body = body.child(uniform_list("items", self.filtered.len(), cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                range.map(|row| {
                    let index = this.filtered[row]; let item = &this.items[index];
                    div().w_full().h(px(80.)).pb_2().child(
                        div().id(index).w_full().h(px(72.)).px_3().flex().items_center().gap_3().cursor_pointer()
                            .rounded_xl().border_1().border_color(cx.theme().border)
                            .hover(|style| style.bg(cx.theme().accent))
                            .child(Self::item_icon(item, 30., if item.kind() == "登录" { "icons/globe.svg" } else { Self::kind_icon(Some(item.kind())) }, cx))
                            .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                                .child(div().truncate().child(item.name.to_string()))
                                .child(div().truncate().text_sm().text_color(cx.theme().muted_foreground)
                                    .child(if item.username.is_empty() { item.kind().into() } else { item.username.to_string() })))
                            .child(div().flex().items_center().gap_1().flex_shrink_0()
                                .child(Self::item_action(("open-item", index), "icons/open.svg", "查看详情", cx)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.open(index, window);
                                        cx.notify();
                                    })))
                                .when(matches!(&item.encrypted.data, rbw::db::EntryData::Login { password: Some(_), .. }), |el| el.child(
                                    Self::item_action(("copy-password", index), "icons/copy.svg", "复制密码", cx)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.copy_password(index);
                                            cx.notify();
                                        })))))
                            .on_click(cx.listener(move |this, _, window, cx| { this.open(index, window); cx.notify(); }))
                    )
                }).collect()
            })).track_scroll(self.scroll.clone()).w_full().flex_1().min_h_0());
            }
        }
        div()
            .key_context("Vault")
            .on_action(cx.listener(|this, _: &QuickQuery, window, cx| {
                let _ = (this, window);
                open_vault_window_mode(cx, true);
            }))
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .map(|el| match window.window_decorations() {
                Decorations::Client { tiling } => el
                    .when(!(tiling.top || tiling.left), |el| {
                        el.rounded_tl(px(8.))
                    })
                    .when(!(tiling.top || tiling.right), |el| {
                        el.rounded_tr(px(8.))
                    }),
                Decorations::Server => el,
            })
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|this, _: &Search, window, cx| {
                this.settings = false;
                if this.unlocked {
                    if this.selected.is_some() {
                        this.back_to_list();
                    }
                    this.search
                        .update(cx, |input, cx| input.focus(window, cx));
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Back, _, cx| {
                if this.folders_open || this.types_open {
                    this.folders_open = false;
                    this.types_open = false;
                    cx.notify();
                    return;
                }
                if this.selected.is_some() {
                    this.back_to_list();
                }
                this.selected = None;
                this.details = None;
                this.revealed.clear();
                this.settings = false;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &LockVault, window, cx| {
                this.clear(window, cx);
                this.busy = true;
                this.work(|client| {
                    Message::Lock(client.simple(Action::Lock))
                });
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Refresh, _, cx| {
                if this.unlocked {
                    this.load(false, true);
                    cx.notify();
                }
            }))
            .child(
                div()
                    .id("client-titlebar")
                    .h(px(56.))
                    .map(|el| match window.window_decorations() {
                        Decorations::Client { tiling } => el
                            .when(!(tiling.top || tiling.left), |el| {
                                el.rounded_tl(px(8.))
                            })
                            .when(!(tiling.top || tiling.right), |el| {
                                el.rounded_tr(px(8.))
                            }),
                        Decorations::Server => el,
                    })
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .when(detail_page, |el| {
                        el.child(
                            Self::item_action(
                                "detail-back",
                                "icons/back.svg",
                                "返回密码库",
                                cx,
                            )
                            .ml_2()
                            .on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.back_to_list();
                                    cx.notify();
                                }),
                            ),
                        )
                    })
                    .child(
                        div()
                            .id("window-drag-area")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_2()
                            .on_mouse_down(
                                MouseButton::Left,
                                |_, window, _| {
                                    window.start_window_move();
                                },
                            )
                            .when(!detail_page, |el| {
                                el.child(
                                    img("icons/icon.svg")
                                        .size(px(32.))
                                        .flex_shrink_0(),
                                )
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .when(!detail_page, |el| {
                                        el.font_weight(FontWeight::BOLD)
                                    })
                                    .child(if detail_page {
                                        format!(
                                            "查看{}",
                                            self.items
                                                [self.selected.unwrap()]
                                            .kind()
                                        )
                                    } else {
                                        APP_NAME.to_string()
                                    }),
                            ),
                    )
                    .when(self.unlocked && !detail_page, |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_2()
                                .mr_2()
                                .child(
                                    Self::header_control(
                                        "同步",
                                        "icons/sync.svg",
                                        "sync",
                                        self.busy,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.load(false, true);
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    Self::header_control(
                                        "锁定",
                                        "icons/lock.svg",
                                        "lock",
                                        false,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            this.clear(window, cx);
                                            this.busy = true;
                                            this.notice = "正在锁定…".into();
                                            this.work(|client| {
                                                Message::Lock(
                                                    client
                                                        .simple(Action::Lock),
                                                )
                                            });
                                            cx.notify();
                                        },
                                    )),
                                ),
                        )
                    })
                    .children(
                        [
                            (
                                "window-minimize",
                                "icons/minimize.svg",
                                "最小化",
                            ),
                            ("window-close", "icons/close.svg", "关闭"),
                        ]
                        .into_iter()
                        .map(|(id, icon, label)| {
                            div()
                                .id(id)
                                .when(id == "window-close", |el| match window
                                    .window_decorations()
                                {
                                    Decorations::Client { tiling }
                                        if !(tiling.top || tiling.right) =>
                                    {
                                        el.rounded_tr(px(8.))
                                    }
                                    _ => el,
                                })
                                .group("window-control")
                                .w(px(40.))
                                .flex_shrink_0()
                                .h_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .text_color(cx.theme().foreground)
                                .hover(|style| {
                                    if id == "window-close" {
                                        style
                                            .bg(rgb(0xc42b1c))
                                            .text_color(rgb(0xffffff))
                                    } else {
                                        style
                                            .bg(cx.theme().muted)
                                            .text_color(cx.theme().primary)
                                    }
                                })
                                .tooltip(move |window, cx| {
                                    Tooltip::new(label).build(window, cx)
                                })
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        if id == "window-minimize" {
                                            window.minimize_window();
                                            return;
                                        }
                                        this.save_window_size();
                                        this.clear_clipboard(cx);
                                        window.remove_window();
                                    },
                                ))
                                .child(
                                    svg()
                                        .path(icon)
                                        .size(px(16.))
                                        .text_color(cx.theme().foreground)
                                        .group_hover(
                                            "window-control",
                                            |style| {
                                                style.text_color(
                                                    if id == "window-close" {
                                                        rgb(0xffffff).into()
                                                    } else {
                                                        cx.theme().primary
                                                    },
                                                )
                                            },
                                        ),
                                )
                        }),
                    ),
            )
            .child(body)
            .when(!self.notice.is_empty(), |el| {
                el.child(
                    div().px_3().py_2().text_sm().child(self.notice.clone()),
                )
            })
            .when(detail_page, |el| {
                el.child(
                    div()
                        .h(px(64.))
                        .px_3()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_3()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().background)
                        .child(
                            div()
                                .id("edit-unavailable")
                                .px_4()
                                .py_2()
                                .rounded_lg()
                                .bg(cx.theme().muted)
                                .text_color(cx.theme().muted_foreground)
                                .cursor_not_allowed()
                                .tooltip(|window, cx| {
                                    Tooltip::new(
                                        "当前为只读版本，尚不支持编辑",
                                    )
                                    .build(window, cx)
                                })
                                .child("编辑"),
                        )
                        .child(div().flex_1())
                        .child(
                            div()
                                .id("archive-unavailable")
                                .size(px(36.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_not_allowed()
                                .tooltip(|window, cx| {
                                    Tooltip::new("当前尚不支持归档")
                                        .build(window, cx)
                                })
                                .child(
                                    svg()
                                        .path("icons/archive.svg")
                                        .size(px(24.))
                                        .text_color(
                                            cx.theme().muted_foreground,
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("delete-unavailable")
                                .size(px(36.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_not_allowed()
                                .tooltip(|window, cx| {
                                    Tooltip::new(
                                        "当前为只读版本，尚不支持删除",
                                    )
                                    .build(window, cx)
                                })
                                .child(
                                    svg()
                                        .path("icons/trash.svg")
                                        .size(px(24.))
                                        .text_color(
                                            cx.theme().muted_foreground,
                                        ),
                                ),
                        ),
                )
            })
            .when(!detail_page, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .gap_2()
                        .px_3()
                        .py_1()
                        .bg(cx.theme().background)
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(
                            Self::bottom_tab(
                                "密码库",
                                "icons/vault.svg",
                                "vault-tab",
                                !self.settings,
                                cx,
                            )
                            .on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.settings = false;
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            Self::bottom_tab(
                                "设置",
                                "icons/settings.svg",
                                "settings-tab",
                                self.settings,
                                cx,
                            )
                            .on_click(
                                cx.listener(|this, _, _, cx| {
                                    if !this.settings {
                                        this.settings_config =
                                            rbw::config::Config::load().ok();
                                    }
                                    this.settings = true;
                                    cx.notify();
                                }),
                            ),
                        ),
                )
            })
            .into_any_element()
    }
}
#[derive(clap::Parser)]
#[command(
    name = "rbw-gui",
    version,
    about = "Desktop vault and password search"
)]
struct Cli {
    /// Open or activate the independent password search window.
    #[arg(long)]
    search: bool,
}

fn main() -> anyhow::Result<()> {
    use clap::Parser as _;
    let cli = Cli::parse();
    let activation = if cli.search {
        instance::Activation::Search
    } else {
        instance::Activation::Main
    };
    let runtime = rbw::dirs::socket_file();
    let mut instance = match instance::acquire(
        runtime.parent().expect("runtime directory"),
        activation,
    )? {
        instance::Start::Primary(instance) => instance,
        instance::Start::Activated => return Ok(()),
    };
    let activations = instance.take_activations();
    Application::new()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            cx.set_global(AppWindows::default());
            cx.set_global(QueryClipboard::default());
            let preferences = Preferences::load(&Preferences::path()).unwrap_or_default();
            cx.set_global(favicon::Cache::new(preferences.favicons));
            #[cfg(target_os = "linux")]
            let screen_locks = screen_lock::listen();
            cx.spawn(async move |cx| loop {
                Timer::after(Duration::from_millis(200)).await;
                if cx
                    .update(|cx| {
                        #[cfg(target_os = "linux")]
                        for event in screen_locks.try_iter() {
                            QueryClipboard::clear(cx);
                            let slots = cx.global::<AppWindows>();
                            let windows = [slots.main.clone(), slots.quick.clone()];
                            for slot in windows.into_iter().flatten() {
                                let _ = slot.handle.update(cx, |_, window, cx| {
                                    let _ = slot.view.update(cx, |view, cx| {
                                        match &event {
                                            screen_lock::Event::Lock => {
                                                view.clear(window, cx);
                                                view.notice = "系统已锁屏".into();
                                            }
                                            screen_lock::Event::Failed(error) => {
                                                view.notice = error.clone();
                                            }
                                        }
                                        cx.notify();
                                    });
                                });
                            }
                            if let screen_lock::Event::Failed(error) = event {
                                eprintln!("{error}");
                            }
                        }
                        if cx
                            .global::<QueryClipboard>()
                            .0
                            .as_ref()
                            .is_some_and(|(_, at)| {
                                at.elapsed() >= Duration::from_secs(30)
                            })
                        {
                            QueryClipboard::clear(cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            })
            .detach();
            cx.bind_keys([
                KeyBinding::new("ctrl-f", Search, Some("Vault")),
                KeyBinding::new("escape", Back, Some("Vault")),
                KeyBinding::new("ctrl-l", LockVault, Some("Vault")),
                KeyBinding::new("ctrl-r", Refresh, Some("Vault")),
                KeyBinding::new("ctrl-k", QuickQuery, Some("Vault")),
            ]);
            #[cfg(target_os = "linux")]
            start_tray_host(cx);
            cx.on_window_closed(|cx| {
                let windows = cx.windows();
                let slots = cx.global_mut::<AppWindows>();
                if slots
                    .main
                    .as_ref()
                    .is_some_and(|slot| !windows.contains(&slot.handle))
                {
                    slots.main = None;
                }
                if slots
                    .quick
                    .as_ref()
                    .is_some_and(|slot| !windows.contains(&slot.handle))
                {
                    slots.quick = None;
                }
                #[cfg(target_os = "linux")]
                {
                    let main_closed =
                        cx.global::<AppWindows>().main.is_none();
                    let quick_closed =
                        cx.global::<AppWindows>().quick.is_none();
                    let host = cx.global_mut::<TrayHost>();
                    if main_closed {
                        host.window_commands = None;
                    }
                    if quick_closed {
                        host.quick_commands = None;
                    }
                }
                if cx.windows().is_empty() {
                    #[cfg(target_os = "linux")]
                    if cx.global::<TrayHost>().handle.is_some() {
                        cx.global_mut::<TrayHost>().window_commands = None;
                        return;
                    }
                    cx.quit();
                }
            })
            .detach();
            open_vault_window_mode(cx, cli.search);
            cx.spawn(async move |cx| loop {
                Timer::after(Duration::from_millis(100)).await;
                // Coalesce duplicate launches without losing either window target.
                let mut main = false;
                let mut search = false;
                for activation in activations.try_iter() {
                    match activation {
                        instance::Activation::Main => main = true,
                        instance::Activation::Search => search = true,
                    }
                }
                if !main && !search {
                    continue;
                }
                if cx
                    .update(|cx| {
                        if main {
                            show_vault_window(cx);
                        }
                        if search {
                            open_vault_window_mode(cx, true);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            })
            .detach();
        });
    drop(instance);
    Ok(())
}

fn show_vault_window(cx: &mut App) {
    open_vault_window_mode(cx, false);
}

fn open_vault_window(cx: &mut App) {
    open_vault_window_mode(cx, false);
}

fn open_vault_window_mode(cx: &mut App, quick: bool) {
    let slots = cx.global::<AppWindows>();
    let existing = if quick { &slots.quick } else { &slots.main }.clone();
    if let Some(slot) = existing {
        if slot
            .handle
            .update(cx, |_, window, cx| {
                window.activate_window();
                if quick {
                    let _ = slot.view.update(cx, |view, cx| {
                        window.focus(&view.search.read(cx).focus_handle(cx))
                    });
                }
                cx.activate(true);
            })
            .is_ok()
        {
            return;
        }
    }
    let saved_size = Preferences::load(&Preferences::path())
        .ok()
        .and_then(|preferences| preferences.window_size)
        .filter(|size| size.is_valid())
        .unwrap_or(WindowSize {
            width: 400.,
            height: 600.,
        });
    let saved_size = if quick {
        WindowSize {
            width: 480.,
            height: 544.,
        }
    } else {
        saved_size
    };
    let bounds = Bounds::centered(
        None,
        size(px(saved_size.width), px(saved_size.height)),
        cx,
    );
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(
                px(340.),
                px(if quick { 64. } else { 460. }),
            )),
            titlebar: Some(TitlebarOptions {
                title: Some(APP_NAME.into()),
                appears_transparent: true,
                ..Default::default()
            }),
            window_decorations: Some(WindowDecorations::Client),
            is_resizable: !quick,
            window_background: if quick {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Opaque
            },
            app_id: Some("rbw-gui".into()),
            ..Default::default()
        },
        |window, cx| {
            let view = cx.new(|cx| VaultApp::new(window, cx, quick));
            let slot = WindowSlot {
                handle: window.window_handle(),
                view: view.downgrade(),
            };
            if quick {
                cx.global_mut::<AppWindows>().quick = Some(slot);
            } else {
                cx.global_mut::<AppWindows>().main = Some(slot);
            }
            cx.new(|cx| Root::new(view, window, cx).compact_frame(quick))
        },
    )
    .expect("无法创建窗口");
    cx.activate(true);
}

// The tray belongs to the application, rather than to a window. Linux GPUI has
// no hide/unhide implementation, so dismissing the window destroys its surface
// and reopening creates a fresh view. No window means no taskbar entry.
#[cfg(target_os = "linux")]
fn start_tray_host(cx: &mut App) {
    let preferences =
        Preferences::load(&Preferences::path()).unwrap_or_default();
    let (tx, commands) = mpsc::channel();
    let (handle, startup_error) = match tray::start(
        tx,
        preferences.tray_appearance.is_dark(cx.theme().is_dark()),
        status::configuration(),
    ) {
        Ok(handle) => (Some(handle), None),
        Err(error) => (None, Some(format!("托盘不可用：{error}"))),
    };
    cx.set_global(TrayHost {
        handle,
        commands,
        window_commands: None,
        quick_commands: None,
        startup_error,
    });
    cx.spawn(async |cx| {
        let (status_tx, status_rx) = mpsc::channel();
        let mut polling = false;
        let mut last_poll = Instant::now();
        let mut hidden_status = None;
        let mut hidden_activity = None;
        let (sync_tx, sync_rx) = mpsc::channel();
        let mut syncing = false;
        loop {
            Timer::after(Duration::from_millis(200)).await;
            if cx
                .update(|cx| {
                    while let Ok(command) =
                        cx.global::<TrayHost>().commands.try_recv()
                    {
                        match &command {
                            tray::Command::QuickQuery => {
                                open_vault_window_mode(cx, true);
                                continue;
                            }
                            tray::Command::Show => {
                                show_vault_window(cx);
                                continue;
                            }
                            tray::Command::Toggle => {
                                let quick =
                                    Preferences::load(&Preferences::path())
                                        .unwrap_or_default()
                                        .tray_click
                                        == TrayClick::PasswordQuery;
                                let host = cx.global::<TrayHost>();
                                let tx = if quick {
                                    &host.quick_commands
                                } else {
                                    &host.window_commands
                                };
                                if !tx.as_ref().is_some_and(|tx| {
                                    tx.send(tray::Command::Toggle).is_ok()
                                }) {
                                    open_vault_window_mode(cx, quick);
                                }
                                continue;
                            }
                            tray::Command::Quit => {
                                QueryClipboard::clear(cx);
                                let slots = cx.global::<AppWindows>();
                                let windows =
                                    [slots.main.clone(), slots.quick.clone()];
                                for slot in windows.into_iter().flatten() {
                                    let _ =
                                        slot.view.update(cx, |view, cx| {
                                            view.clear_clipboard(cx);
                                            view.save_window_size();
                                        });
                                }
                                if let Some(handle) =
                                    cx.global_mut::<TrayHost>().handle.take()
                                {
                                    let _ = handle.shutdown();
                                }
                                cx.quit();
                                return;
                            }
                            _ => {}
                        }
                        if matches!(command, tray::Command::Sync) && syncing {
                            continue;
                        }
                        if !cx.windows().is_empty() {
                            let host = cx.global::<TrayHost>();
                            if let Some(tx) = host
                                .window_commands
                                .as_ref()
                                .or(host.quick_commands.as_ref())
                            {
                                let _ = tx.send(command.clone());
                                if matches!(command, tray::Command::Lock)
                                    && host.window_commands.is_some()
                                {
                                    let slot = cx
                                        .global::<AppWindows>()
                                        .quick
                                        .clone();
                                    if let Some(slot) = slot {
                                        let _ = slot.handle.update(
                                            cx,
                                            |_, window, cx| {
                                                let _ = slot.view.update(
                                                    cx,
                                                    |view, cx| {
                                                        view.clear(window, cx)
                                                    },
                                                );
                                            },
                                        );
                                    }
                                }
                                continue;
                            }
                        }
                        match command {
                            tray::Command::QuickQuery => {
                                open_vault_window_mode(cx, true)
                            }
                            tray::Command::Show | tray::Command::Toggle => {
                                open_vault_window(cx)
                            }
                            tray::Command::Sync => {
                                syncing = true;
                                hidden_activity =
                                    Some(status::Status::Syncing);
                                let unlocked = hidden_status
                                    .is_some_and(|(_, unlocked)| unlocked);
                                let state = status::Status::resolve(
                                    status::configuration(),
                                    unlocked,
                                    hidden_activity,
                                );
                                hidden_status = Some((state, unlocked));
                                if let Some(handle) =
                                    &cx.global::<TrayHost>().handle
                                {
                                    tray::set_status(handle, state, unlocked);
                                }
                                let tx = sync_tx.clone();
                                std::thread::spawn(move || {
                                    let client = Client::new();
                                    let result =
                                        client.ensure_agent().and_then(
                                            |()| client.simple(Action::Sync),
                                        );
                                    let _ =
                                        tx.send(result.map_err(|error| {
                                            format!("{error:#}")
                                        }));
                                });
                            }
                            tray::Command::SyncFinished(_) => {}
                            tray::Command::Lock => {
                                hidden_activity = None;
                                let tx = status_tx.clone();
                                std::thread::spawn(move || {
                                    let result =
                                        Client::new().simple(Action::Lock);
                                    let activity =
                                        result.err().and_then(|error| {
                                            status::failure(&format!(
                                                "{error:#}"
                                            ))
                                        });
                                    let unlocked = Client::new()
                                        .is_unlocked()
                                        .unwrap_or(false);
                                    let _ = tx.send((unlocked, activity));
                                });
                            }
                            tray::Command::Quit => {
                                if let Some(handle) =
                                    cx.global_mut::<TrayHost>().handle.take()
                                {
                                    let _ = handle.shutdown();
                                }
                                cx.quit();
                                return;
                            }
                        }
                    }
                    while let Ok(result) = sync_rx.try_recv() {
                        syncing = false;
                        hidden_activity = result
                            .as_ref()
                            .err()
                            .and_then(|error| status::failure(error));
                        let host = cx.global::<TrayHost>();
                        for tx in
                            [&host.window_commands, &host.quick_commands]
                                .into_iter()
                                .flatten()
                        {
                            let _ = tx.send(tray::Command::SyncFinished(
                                result.clone(),
                            ));
                        }
                        // Apply completion on the next lock-status result, even
                        // if an older status poll was already in flight.
                        last_poll = Instant::now() - Duration::from_secs(1);
                    }
                    while let Ok((unlocked, activity)) = status_rx.try_recv()
                    {
                        if !unlocked {
                            QueryClipboard::clear(cx);
                        }
                        polling = false;
                        // Transient operation errors must not stick forever in
                        // the tray; a fresh successful lock poll restores the
                        // durable configuration/lock state. Keep only an
                        // in-flight sync indicator until its completion.
                        if syncing {
                            if activity.is_some() {
                                hidden_activity = activity;
                            }
                        } else {
                            hidden_activity = activity;
                        }
                        if cx.windows().is_empty() {
                            let configuration = status::configuration();
                            let state = status::Status::resolve(
                                configuration,
                                unlocked,
                                hidden_activity,
                            );
                            if hidden_status != Some((state, unlocked)) {
                                hidden_status = Some((state, unlocked));
                                if let Some(handle) =
                                    &cx.global::<TrayHost>().handle
                                {
                                    tray::set_status(handle, state, unlocked);
                                }
                            }
                        }
                    }
                    if !cx.windows().is_empty() {
                        hidden_status = None;
                    }
                    if cx.windows().is_empty()
                        && !polling
                        && last_poll.elapsed() >= Duration::from_secs(1)
                    {
                        polling = true;
                        last_poll = Instant::now();
                        let tx = status_tx.clone();
                        std::thread::spawn(move || {
                            let unlocked =
                                Client::new().is_unlocked().unwrap_or(false);
                            let _ = tx.send((unlocked, None));
                        });
                    }
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
}
