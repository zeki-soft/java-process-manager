//! 通知領域の表示と操作。メニューやアイコンにはメインスレッドからだけ触れる。

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashSet},
    env, fs,
    sync::Mutex,
    time::{Duration, Instant},
};

use java_manager_core::{
    apps::{AppState, AutoRestartStatus, Overview, Readiness},
    client::{Client, ClientError},
    paths::Paths,
};
use tauri::{AppHandle, Manager};
use tray_icon::menu::{self as muda, CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use uuid::Uuid;
use windows_sys::Win32::UI::Shell::{
    NIF_INFO, NIIF_INFO, NIIF_WARNING, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
};

use crate::{CommandError, autostart};

const TITLE: &str = "Java Process Manager";
pub(crate) const ID: &str = "java-manager-tray";
const OPEN: &str = "tray:open";
const AUTOSTART: &str = "tray:autostart";
const QUIT: &str = "tray:quit";
const INTERVAL: Duration = Duration::from_secs(2);

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

#[derive(Default)]
pub(crate) struct Shared {
    refreshed_at: tokio::sync::Mutex<Option<Instant>>,
    errors: Mutex<BTreeMap<String, CommandError>>,
}

impl Shared {
    pub(crate) fn clear_error(&self, id: &str) {
        self.errors.lock().unwrap().remove(id);
    }
}

pub(crate) fn errors(app: &AppHandle) -> BTreeMap<String, CommandError> {
    app.state::<Shared>().errors.lock().unwrap().clone()
}

#[derive(Clone, Copy)]
enum Operation {
    Start,
    Stop,
    Restart,
}

impl Operation {
    const ALL: [Self; 3] = [Self::Start, Self::Stop, Self::Restart];

    fn name(self) -> &'static str {
        match self {
            Self::Start => "起動",
            Self::Stop => "停止",
            Self::Restart => "再起動",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
        }
    }

    fn available(self, entry: &Entry) -> bool {
        match self {
            Self::Start => entry.state != AppState::Running && !entry.config_error,
            // 再起動を待っている間の停止は、予定の取りやめになる。
            Self::Stop => entry.state == AppState::Running || entry.is_waiting(),
            Self::Restart => entry.state == AppState::Running && !entry.config_error,
        }
    }
}

#[derive(PartialEq, Eq)]
struct Entry {
    id: String,
    name: String,
    state: AppState,
    readiness: Option<Readiness>,
    auto_restart: Option<AutoRestartStatus>,
    config_error: bool,
}

impl Entry {
    fn is_waiting(&self) -> bool {
        self.auto_restart
            .as_ref()
            .is_some_and(AutoRestartStatus::is_waiting)
    }

    fn is_exhausted(&self) -> bool {
        self.auto_restart
            .as_ref()
            .is_some_and(|plan| plan.exhausted)
    }

    fn label(&self) -> String {
        let waiting = self.auto_restart.as_ref().filter(|plan| plan.is_waiting());
        let state = match self.state {
            AppState::Running => match self.readiness {
                None => "● 実行中",
                Some(Readiness::Starting) => "◌ 起動中・準備待ち",
                Some(Readiness::Ready) => "● 稼働中",
                Some(Readiness::TimedOut) => "▲ 準備未確認・時間切れ",
            },
            AppState::Stopped if self.config_error => "▲ 設定エラー",
            AppState::Stopped => "○ 停止",
            AppState::Failed => match waiting {
                Some(plan) => &format!("◌ 再起動待ち {}/{}", plan.attempt, plan.max_retries),
                None => "▲ 異常終了",
            },
        };
        let name = self.name.replace(char::is_control, " ").replace('&', "&&");
        format!("{name}（{state}）")
    }
}

struct Tray {
    icon: TrayIcon,
    guid: Uuid,
    normal_icon: Icon,
    failed_icon: Icon,
    menu_items: MenuItems,
    entries: Vec<Entry>,
    connected: bool,
    pending: HashSet<String>,
    close_notice_sent: bool,
}

struct MenuItems {
    open: MenuItem,
    autostart: CheckMenuItem,
    quit: MenuItem,
    apps: BTreeMap<String, [(Operation, MenuItem); 3]>,
}

pub(crate) fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let image = app
        .default_window_icon()
        .ok_or("トレイのアイコンがありません")?;
    let (width, height) = (image.width(), image.height());
    let normal_icon = Icon::from_rgba(image.rgba().to_vec(), width, height)?;
    let failed_icon = Icon::from_rgba(
        add_failure_badge(image.rgba(), width, height),
        width,
        height,
    )?;
    // WindowsはGUIDを実行ファイルのパスと関連付ける。別の場所のビルドと共有しない。
    let executable = env::current_exe()?;
    let identity = format!("{}\n{}", app.config().identifier, executable.display());
    let guid = Uuid::new_v5(&Uuid::NAMESPACE_OID, identity.as_bytes());
    let mut menu_items = MenuItems::new();
    let icon = TrayIconBuilder::new()
        .with_id(ID)
        .with_guid(guid.as_u128())
        .with_icon(normal_icon.clone())
        .with_tooltip(format!("{TITLE}\nバックエンド未接続"))
        .with_menu_on_left_click(false)
        .with_menu(Box::new(menu_items.build(&[], false, &HashSet::new())?))
        .build()?;
    TRAY.set(Some(Tray {
        icon,
        guid,
        normal_icon,
        failed_icon,
        menu_items,
        entries: Vec::new(),
        connected: false,
        pending: HashSet::new(),
        close_notice_sent: false,
    }));

    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(INTERVAL).await;
            let Some(window) = handle.get_webview_window("main") else {
                break;
            };
            if window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false) {
                continue;
            }
            let shared = handle.state::<Shared>();
            let mut last = shared.refreshed_at.lock().await;
            // WebViewのタイマーが動いていれば、その更新を使う。
            if last.is_none_or(|time| time.elapsed() >= INTERVAL) {
                let _ = read_overview(&handle, &mut last).await;
            }
        }
    });
    Ok(())
}

pub(crate) fn remove() {
    TRAY.set(None);
}

pub(crate) fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub(crate) async fn refresh(app: &AppHandle) -> Result<Overview, ClientError> {
    let shared = app.state::<Shared>();
    let mut last = shared.refreshed_at.lock().await;
    read_overview(app, &mut last).await
}

async fn read_overview(
    app: &AppHandle,
    last: &mut Option<Instant>,
) -> Result<Overview, ClientError> {
    let result = async { Client::for_current_user()?.overview().await }.await;
    *last = Some(Instant::now());
    let entries = result.as_ref().ok().map(|overview| {
        overview
            .apps
            .iter()
            .map(|app| Entry {
                id: app.status.id.clone(),
                name: app.status.name.clone(),
                state: app.status.state,
                readiness: app.status.readiness,
                auto_restart: app.status.auto_restart.clone(),
                config_error: app.config_error.is_some() || !app.registered,
            })
            .collect()
    });
    let _ = app.run_on_main_thread(move || with_tray(|tray| tray.update(entries)));
    result
}

pub(crate) fn set_autostart_checked(enabled: bool) {
    with_tray(|tray| {
        tray.menu_items.autostart.set_checked(enabled);
    });
}

pub(crate) fn menu_event(app: &AppHandle, menu_id: &str) {
    match menu_id {
        OPEN => return show_window(app),
        AUTOSTART => {
            let next = !autostart::is_enabled().unwrap_or(false);
            match autostart::set_enabled(next) {
                Ok(state) => with_tray(|tray| tray.menu_items.autostart.set_checked(state)),
                Err(error) => with_tray(|tray| {
                    tray.menu_items.autostart.set_checked(!next);
                    tray.notify(
                        "自動起動を変更できませんでした",
                        &error.to_string(),
                        NIIF_WARNING,
                    );
                }),
            }
            return;
        }
        QUIT => return app.exit(0),
        _ => {}
    }

    let Some((key, id)) = menu_id
        .strip_prefix("tray:")
        .and_then(|id| id.split_once(':'))
    else {
        return;
    };
    let operation = match key {
        "start" => Operation::Start,
        "stop" => Operation::Stop,
        "restart" => Operation::Restart,
        _ => return,
    };
    let mut name = None;
    with_tray(|tray| {
        let entry = tray.entries.iter().find(|entry| entry.id == id);
        if let Some(entry) = entry.filter(|entry| tray.connected && operation.available(entry))
            && tray.pending.insert(id.to_owned())
        {
            name = Some(entry.name.clone());
            tray.update_menu();
        }
    });
    let Some(name) = name else { return };
    app.state::<Shared>().clear_error(id);
    let (app, id) = (app.clone(), id.to_owned());
    tauri::async_runtime::spawn(async move {
        let result = async {
            let client = Client::for_current_user()?;
            match operation {
                Operation::Start => client.start(&id, false).await,
                Operation::Stop => client.stop(&id, false).await,
                Operation::Restart => client.restart(&id, false).await,
            }
        }
        .await;
        let failed = result.is_err();
        if let Err(error) = result {
            app.state::<Shared>()
                .errors
                .lock()
                .unwrap()
                .insert(id.clone(), error.into());
        }
        let _ = refresh(&app).await;
        let _ = app.run_on_main_thread(move || {
            with_tray(|tray| {
                tray.pending.remove(&id);
                tray.update_menu();
                if failed {
                    tray.notify(
                        "操作に失敗しました",
                        &format!(
                            "{name}の{}に失敗しました。管理画面で理由を確認できます。",
                            operation.name()
                        ),
                        NIIF_WARNING,
                    );
                }
            })
        });
    });
}

fn with_tray(f: impl FnOnce(&mut Tray)) {
    TRAY.with_borrow_mut(|tray| {
        if let Some(tray) = tray {
            f(tray);
        }
    });
}

impl MenuItems {
    fn new() -> Self {
        let enabled = autostart::is_enabled().unwrap_or(false);
        Self {
            open: MenuItem::with_id(OPEN, format!("{TITLE} を開く"), true, None),
            autostart: CheckMenuItem::with_id(
                AUTOSTART,
                "Windowsログオン時に自動起動",
                true,
                enabled,
                None,
            ),
            quit: MenuItem::with_id(QUIT, "終了", true, None),
            apps: BTreeMap::new(),
        }
    }

    fn build(
        &mut self,
        entries: &[Entry],
        connected: bool,
        pending: &HashSet<String>,
    ) -> muda::Result<Menu> {
        let menu = Menu::new();
        menu.append(&self.open)?;
        menu.append(&PredefinedMenuItem::separator())?;
        self.apps
            .retain(|id, _| entries.iter().any(|entry| entry.id == *id));
        if !connected {
            menu.append(&MenuItem::new("バックエンド未接続", false, None))?;
        } else if entries.is_empty() {
            menu.append(&MenuItem::new("登録したアプリはありません", false, None))?;
        } else {
            for entry in entries {
                let busy = pending.contains(&entry.id);
                let label = if busy {
                    format!("{}・操作中…", entry.label())
                } else {
                    entry.label()
                };
                // メニューを更新しても、既存の操作のWindowsコマンドIDを維持する。
                let items = self.apps.entry(entry.id.clone()).or_insert_with(|| {
                    Operation::ALL.map(|operation| {
                        let id = format!("tray:{}:{}", operation.key(), entry.id);
                        (
                            operation,
                            MenuItem::with_id(id, operation.name(), true, None),
                        )
                    })
                });
                let submenu = Submenu::new(&label, !busy);
                for (_, item) in items
                    .iter()
                    .filter(|(operation, _)| operation.available(entry))
                {
                    submenu.append(item)?;
                }
                if submenu.items().is_empty() {
                    menu.append(&MenuItem::new(label, false, None))?;
                } else {
                    menu.append(&submenu)?;
                }
            }
        }
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&self.autostart)?;
        menu.append(&self.quit)?;
        Ok(menu)
    }
}

impl Tray {
    fn update_menu(&mut self) {
        match self
            .menu_items
            .build(&self.entries, self.connected, &self.pending)
        {
            Ok(menu) => self.icon.set_menu(Some(Box::new(menu))),
            Err(error) => eprintln!("トレイメニューを更新できません: {error}"),
        }
    }

    fn update(&mut self, entries: Option<Vec<Entry>>) {
        let connected = entries.is_some();
        if connected == self.connected
            && entries
                .as_ref()
                .is_none_or(|entries| *entries == self.entries)
        {
            return;
        }
        let (exhausted, crashed): (Vec<_>, Vec<_>) = entries
            .iter()
            .flat_map(|entries| new_crashes(&self.entries, entries))
            .filter(|entry| !self.pending.contains(&entry.id))
            .partition(|entry| entry.is_exhausted());
        for (title, entries) in [
            ("Javaアプリが異常終了しました", crashed),
            ("自動再起動に失敗しました", exhausted),
        ] {
            if !entries.is_empty() {
                let names: Vec<_> = entries.iter().map(|entry| entry.name.as_str()).collect();
                self.notify(title, &names.join("、"), NIIF_WARNING);
            }
        }
        if let Some(entries) = entries {
            self.entries = entries;
        }
        self.connected = connected;
        self.update_menu();

        let running = self
            .entries
            .iter()
            .filter(|entry| entry.state == AppState::Running)
            .count();
        let failed = self
            .entries
            .iter()
            .filter(|entry| entry.state == AppState::Failed)
            .count();
        let stopped = self.entries.len() - running - failed;
        let icon = if failed > 0 {
            &self.failed_icon
        } else {
            &self.normal_icon
        };
        let _ = self.icon.set_icon(Some(icon.clone()));
        let tooltip = if connected {
            format!("{TITLE}\n実行中 {running}・停止 {stopped}・異常終了 {failed}")
        } else {
            format!("{TITLE}\nバックエンド未接続")
        };
        let _ = self.icon.set_tooltip(Some(tooltip));
    }

    fn notify(&self, title: &str, message: &str, flags: u32) -> bool {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.icon.window_handle(),
            guidItem: windows_sys::core::GUID::from_u128(self.guid.as_u128()),
            uFlags: NIF_INFO | windows_sys::Win32::UI::Shell::NIF_GUID,
            dwInfoFlags: flags,
            ..Default::default()
        };
        for (destination, source) in [
            (&mut data.szInfoTitle[..], title),
            (&mut data.szInfo[..], message),
        ] {
            let mut offset = 0;
            for character in source.chars() {
                let length = character.len_utf16();
                if offset + length >= destination.len() {
                    break;
                }
                character.encode_utf16(&mut destination[offset..offset + length]);
                offset += length;
            }
        }
        // SAFETY: dataの参照は呼び出し中有効で、識別子はこのTrayIconのもの。
        let sent = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } != 0;
        if !sent {
            eprintln!("Windowsの通知を表示できません: {title}");
        }
        sent
    }
}

/// 新しく落ちて、もう自動では再起動しないアプリ。再起動を待つ間は知らせない。
fn new_crashes<'a>(previous: &'a [Entry], current: &'a [Entry]) -> impl Iterator<Item = &'a Entry> {
    current.iter().filter(|entry| {
        entry.state == AppState::Failed
            && !entry.is_waiting()
            && previous.iter().any(|old| {
                old.id == entry.id
                    && (old.state == AppState::Running
                        || entry.is_exhausted() && !old.is_exhausted())
            })
    })
}

pub(crate) fn notify_hidden() {
    with_tray(|tray| {
        if tray.close_notice_sent {
            return;
        }
        let marker = Paths::for_current_user()
            .ok()
            .map(|paths| paths.state_file().with_file_name("tray-close-notified"));
        if marker.as_ref().is_some_and(|path| path.is_file()) {
            tray.close_notice_sent = true;
            return;
        }
        tray.close_notice_sent = tray.notify(
            TITLE,
            "通知領域で動作を続けています。アイコンから管理画面を開けます。",
            NIIF_INFO,
        );
        if tray.close_notice_sent
            && let Some(marker) = marker
        {
            if let Some(folder) = marker.parent() {
                let _ = fs::create_dir_all(folder);
            }
            let _ = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(marker);
        }
    });
}

fn add_failure_badge(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut image = rgba.to_vec();
    let radius = f64::from(width.min(height)) * 0.23;
    let center_x = f64::from(width) - radius;
    let center_y = f64::from(height) - radius;
    for (index, pixel) in image.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = (index % width as usize) as f64 + 0.5;
        let y = (index / width as usize) as f64 + 0.5;
        let distance = (x - center_x).hypot(y - center_y);
        if distance <= radius {
            let color = if distance < radius * 0.78 {
                [218, 38, 49, 255]
            } else {
                [255, 255, 255, 255]
            };
            *pixel = color;
        }
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    use tray_icon::menu::ContextMenu;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetMenuItemID, GetSubMenu};

    fn app(id: &str, state: AppState) -> Entry {
        Entry {
            id: id.to_owned(),
            name: id.to_owned(),
            state,
            readiness: None,
            auto_restart: None,
            config_error: false,
        }
    }

    #[test]
    fn crash_notifications_follow_running_to_failed_transitions() {
        let previous = [
            app("api", AppState::Running),
            app("batch", AppState::Failed),
        ];
        let current = [
            app("api", AppState::Failed),
            app("batch", AppState::Failed),
            app("new", AppState::Failed),
        ];
        let crashed: Vec<_> = new_crashes(&previous, &current)
            .map(|app| app.id.as_str())
            .collect();

        assert_eq!(crashed, ["api"]);
        assert_eq!(new_crashes(&current, &current).count(), 0);
    }

    #[test]
    fn notifies_auto_restarted_apps_only_when_retries_run_out() {
        let entry = |state, waiting: bool, exhausted: bool| Entry {
            auto_restart: Some(AutoRestartStatus {
                attempt: 2,
                max_retries: 3,
                next_retry_at: waiting.then(Default::default),
                exhausted,
                last_error: None,
            }),
            ..app("api", state)
        };
        let notified = |old: &Entry, new: &Entry| {
            new_crashes(std::slice::from_ref(old), std::slice::from_ref(new)).count() == 1
        };
        let running = entry(AppState::Running, false, false);
        let waiting = entry(AppState::Failed, true, false);
        let exhausted = entry(AppState::Failed, false, true);
        assert!(!notified(&running, &waiting));
        assert!(notified(&running, &exhausted));
        // 起動してすぐ落ちると、動いている間を見ないまま上限に達する。
        assert!(notified(&waiting, &exhausted));
        assert!(!notified(&exhausted, &exhausted));
        // 利用者が取りやめた。
        assert!(!notified(&waiting, &app("api", AppState::Failed)));

        assert_eq!(waiting.label(), "api（◌ 再起動待ち 2/3）");
        assert_eq!(exhausted.label(), "api（▲ 異常終了）");
        assert!(Operation::Stop.available(&waiting));
        assert!(Operation::Start.available(&waiting));
        assert!(!Operation::Stop.available(&exhausted));
    }

    #[test]
    fn labels_running_apps_by_readiness() {
        let label = |readiness| {
            Entry {
                readiness,
                ..app("api", AppState::Running)
            }
            .label()
        };
        assert_eq!(label(None), "api（● 実行中）");
        assert_eq!(
            label(Some(Readiness::Starting)),
            "api（◌ 起動中・準備待ち）"
        );
        assert_eq!(label(Some(Readiness::Ready)), "api（● 稼働中）");
        assert_eq!(
            label(Some(Readiness::TimedOut)),
            "api（▲ 準備未確認・時間切れ）"
        );
    }

    #[test]
    fn rebuilding_the_menu_preserves_native_command_ids() {
        let mut items = MenuItems::new();
        let mut entries = [
            app("api", AppState::Running),
            app("batch", AppState::Stopped),
        ];
        let pending = HashSet::new();
        let before = items.build(&entries, true, &pending).unwrap();
        entries[0].state = AppState::Stopped;
        let after = items.build(&entries, true, &pending).unwrap();

        let (previous, next) = (before.hpopupmenu() as _, after.hpopupmenu() as _);
        // SAFETY: 両方のMenuが生存中で、取得したサブメニューも同じ寿命を持つ。
        unsafe {
            let before_batch = GetSubMenu(previous, 3);
            let after_batch = GetSubMenu(next, 3);
            let start = GetMenuItemID(before_batch, 0);
            assert_ne!(start, u32::MAX);
            assert_eq!(start, GetMenuItemID(after_batch, 0));
            assert_eq!(GetMenuItemID(previous, 0), GetMenuItemID(next, 0));
        }
    }
}
