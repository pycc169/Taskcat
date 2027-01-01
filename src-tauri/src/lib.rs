mod calendar;
mod countdown;
mod reminder;

use chrono::NaiveDate;
use countdown::Countdown;
use reminder::{Reminder, ReminderInput};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoreFile {
    #[serde(default)]
    reminders: Vec<Reminder>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum OverlayPosition {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    Center,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl Default for OverlayPosition {
    fn default() -> Self {
        Self::BottomRight
    }
}

fn default_volume() -> u8 {
    100
}

const DEFAULT_SNOOZE_MINUTES: u32 = 30;
const MIN_SNOOZE_MINUTES: u32 = 1;
const MAX_SNOOZE_MINUTES: u32 = 1440;

fn default_snooze_minutes() -> u32 {
    DEFAULT_SNOOZE_MINUTES
}

#[derive(Debug, Serialize, Deserialize)]
struct SettingsFile {
    #[serde(default)]
    overlay_position: OverlayPosition,
    #[serde(default = "default_volume")]
    volume: u8,
    #[serde(default = "default_snooze_minutes")]
    snooze_minutes: u32,
    #[serde(default)]
    active_countdown_id: Option<String>,
}

impl Default for SettingsFile {
    fn default() -> Self {
        Self {
            overlay_position: OverlayPosition::default(),
            volume: default_volume(),
            snooze_minutes: default_snooze_minutes(),
            active_countdown_id: None,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct OverridesFile {
    #[serde(default)]
    entries: Vec<calendar::CalendarOverride>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CalendarImportResult {
    entries: Vec<calendar::CalendarOverride>,
    holiday_count: usize,
    workday_count: usize,
}

#[derive(Debug, Default)]
struct OverlayState {
    queue: VecDeque<Reminder>,
    current: Option<Reminder>,
}

const COUNTDOWN_WIDTH: f64 = 192.0;
const COUNTDOWN_HEIGHT: f64 = 176.0;
const COUNTDOWN_COLLAPSED_SIZE: f64 = 44.0;
const COUNTDOWN_ICON_SNAP_DISTANCE: f64 = 56.0;
const OVERLAY_WIDTH: f64 = 352.0;
const OVERLAY_HEIGHT: f64 = 288.0;

#[derive(Debug, Default)]
struct CountdownWindowState {
    collapsed: bool,
}

struct AppState {
    reminders: Mutex<Vec<Reminder>>,
    overlay: Mutex<OverlayState>,
    data_file: PathBuf,
    settings_file: PathBuf,
    overrides_file: PathBuf,
    overlay_position: Mutex<OverlayPosition>,
    volume: Mutex<u8>,
    snooze_minutes: Mutex<u32>,
    countdowns: Mutex<Vec<Countdown>>,
    countdowns_file: PathBuf,
    active_countdown: Mutex<Option<String>>,
    countdown_window: Mutex<CountdownWindowState>,
    /// 提醒悬浮窗内可点击区域（逻辑像素坐标 [x1, y1, x2, y2]），其余透明区域鼠标穿透
    overlay_hit_rects: Mutex<Vec<[f64; 4]>>,
}

fn app_data_file() -> PathBuf {
    let base = if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
    };
    base.unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
        .join("com.tixingmao.desktop")
        .join("reminders.json")
}

fn load_reminders(path: &Path) -> Result<Vec<Reminder>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw =
        std::fs::read_to_string(path).map_err(|error| format!("无法读取提醒数据：{error}"))?;
    let store: StoreFile =
        serde_json::from_str(&raw).map_err(|error| format!("提醒数据格式损坏：{error}"))?;
    Ok(store.reminders)
}

fn persist_reminders(path: &Path, reminders: &[Reminder]) -> Result<(), String> {
    let data = StoreFile {
        reminders: reminders.to_vec(),
    };
    let json = serde_json::to_string_pretty(&data)
        .map_err(|error| format!("无法序列化提醒数据：{error}"))?;
    std::fs::write(path, json).map_err(|error| format!("无法保存提醒数据：{error}"))
}

fn load_settings(path: &Path) -> Result<SettingsFile, String> {
    if !path.exists() {
        return Ok(SettingsFile::default());
    }
    let raw = std::fs::read_to_string(path).map_err(|error| format!("无法读取设置：{error}"))?;
    serde_json::from_str(&raw).map_err(|error| format!("设置数据格式损坏：{error}"))
}

fn persist_settings(path: &Path, settings: &SettingsFile) -> Result<(), String> {
    let json = serde_json::to_string_pretty(settings)
        .map_err(|error| format!("无法序列化设置：{error}"))?;
    std::fs::write(path, json).map_err(|error| format!("无法保存设置：{error}"))
}

fn load_calendar_overrides(
    path: &Path,
) -> Result<Vec<calendar::CalendarOverride>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read_to_string(path)
        .map_err(|error| format!("无法读取假期设置：{error}"))?;
    let store: OverridesFile = serde_json::from_str(&raw)
        .map_err(|error| format!("假期设置格式损坏：{error}"))?;
    Ok(store.entries)
}

fn persist_calendar_overrides(
    path: &Path,
    entries: &[calendar::CalendarOverride],
) -> Result<(), String> {
    let json = serde_json::to_string_pretty(&OverridesFile {
        entries: entries.to_vec(),
    })
    .map_err(|error| format!("无法序列化假期设置：{error}"))?;
    std::fs::write(path, json).map_err(|error| format!("无法保存假期设置：{error}"))
}

fn notify_reminders_changed(app: &AppHandle) {
    let _ = app.emit_to("main", "reminders-changed", ());
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn emit_countdown_collapsed(app: &AppHandle, collapsed: bool) {
    let _ = app.emit_to("countdown", "countdown-collapsed", collapsed);
}

fn work_area_origin_size(monitor: &tauri::Monitor) -> (i32, i32, i32, i32) {
    let work = monitor.work_area();
    (
        work.position.x,
        work.position.y,
        work.size.width as i32,
        work.size.height as i32,
    )
}

fn snap_icon_axis(pos: i32, area_start: i32, max_pos: i32, scale: f64) -> i32 {
    if max_pos <= area_start {
        return area_start;
    }
    let threshold = (COUNTDOWN_ICON_SNAP_DISTANCE * scale).round() as i32;
    if pos - area_start <= threshold {
        area_start
    } else if max_pos - pos <= threshold {
        max_pos
    } else {
        pos.clamp(area_start, max_pos)
    }
}

fn set_countdown_expanded(app: &AppHandle) {
    let Some(window) = app.get_webview_window("countdown") else {
        return;
    };
    let state = app.state::<AppState>();
    let was_collapsed = {
        let Ok(mut ws) = state.countdown_window.lock() else {
            return;
        };
        let prev = ws.collapsed;
        ws.collapsed = false;
        prev
    };
    if !was_collapsed {
        return;
    }

    let scale = window.scale_factor().unwrap_or(1.0);
    let width = (COUNTDOWN_WIDTH * scale).round().max(1.0) as i32;
    let height = (COUNTDOWN_HEIGHT * scale).round().max(1.0) as i32;
    let icon_pos = window.outer_position().ok();
    let icon_size = window.outer_size().ok();
    let fallback_icon = (COUNTDOWN_COLLAPSED_SIZE * scale).round() as i32;

    // 以“小圆图标当前所在位置”为中心展开，避免拖动小图标后跳回旧位置；不强制额外安全边距
    let target = icon_pos.map(|p| {
        let iw = icon_size.map(|s| s.width as i32).unwrap_or(fallback_icon);
        let ih = icon_size.map(|s| s.height as i32).unwrap_or(fallback_icon);
        (p.x + iw / 2 - width / 2, p.y + ih / 2 - height / 2)
    });

    let (x, y) = if let Some(monitor) = window.current_monitor().ok().flatten() {
        let (wx, wy, ww, wh) = work_area_origin_size(&monitor);
        let max_x = (wx + ww - width).max(wx);
        let max_y = (wy + wh - height).max(wy);
        match target {
            Some((tx, ty)) => (tx.clamp(wx, max_x), ty.clamp(wy, max_y)),
            None => (wx, wy),
        }
    } else {
        target.unwrap_or((0, 0))
    };

    let _ = window.set_size(tauri::PhysicalSize::new(width as u32, height as u32));
    let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
    emit_countdown_collapsed(app, false);
}

fn show_countdown_window(app: &AppHandle) {
    let collapsed = app
        .state::<AppState>()
        .countdown_window
        .lock()
        .map(|ws| ws.collapsed)
        .unwrap_or(false);
    if collapsed {
        set_countdown_expanded(app);
    }
    if let Some(window) = app.get_webview_window("countdown") {
        let _ = window.show();
        let _ = window.set_always_on_top(true);
    }
}

fn hide_countdown_widget_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("countdown") {
        let _ = window.hide();
    }
}

fn save_current_settings(state: &AppState) -> Result<(), String> {
    let overlay_position = *state
        .overlay_position
        .lock()
        .map_err(|_| "显示位置设置暂时不可用".to_string())?;
    let volume = *state
        .volume
        .lock()
        .map_err(|_| "提示音音量设置暂时不可用".to_string())?;
    let snooze_minutes = *state
        .snooze_minutes
        .lock()
        .map_err(|_| "稍后提醒时间设置暂时不可用".to_string())?;
    let active_countdown_id = state
        .active_countdown
        .lock()
        .map_err(|_| "倒计时状态暂时不可用".to_string())?
        .clone();
    persist_settings(
        &state.settings_file,
        &SettingsFile {
            overlay_position,
            volume,
            snooze_minutes,
            active_countdown_id,
        },
    )
}

fn active_countdown_snapshot(state: &AppState) -> Result<Option<Countdown>, String> {
    let active_id = state
        .active_countdown
        .lock()
        .map_err(|_| "倒计时状态暂时不可用".to_string())?
        .clone();
    let Some(active_id) = active_id else {
        return Ok(None);
    };
    let countdowns = state
        .countdowns
        .lock()
        .map_err(|_| "倒计时状态暂时不可用".to_string())?;
    Ok(countdowns
        .iter()
        .find(|item| item.id == active_id)
        .cloned())
}

fn broadcast_countdowns(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let active = active_countdown_snapshot(state)?;
    let _ = app.emit_to("countdown", "countdown-changed", active);
    let _ = app.emit_to("main", "countdowns-changed", ());
    Ok(())
}

fn hide_overlay(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("overlay") {
        let _ = window.hide();
    }
}

fn position_overlay(window: &tauri::WebviewWindow, position: OverlayPosition) {
    let Ok(Some(monitor)) = window.primary_monitor() else {
        return;
    };
    let scale = monitor.scale_factor();
    let monitor_size = monitor.size();
    let monitor_position = monitor.position();
    let width = (OVERLAY_WIDTH * scale) as i32;
    let height = (OVERLAY_HEIGHT * scale) as i32;
    let margin_x = (20.0 * scale) as i32;
    let margin_top = (24.0 * scale) as i32;
    let margin_bottom = (56.0 * scale) as i32;
    let left = monitor_position.x + margin_x;
    let right = monitor_position.x + monitor_size.width as i32 - width - margin_x;
    let top = monitor_position.y + margin_top;
    let bottom = monitor_position.y + monitor_size.height as i32 - height - margin_bottom;
    let center_x = monitor_position.x + (monitor_size.width as i32 - width) / 2;
    let center_y = monitor_position.y + (monitor_size.height as i32 - height) / 2;
    let (x, y) = match position {
        OverlayPosition::TopLeft => (left, top),
        OverlayPosition::TopCenter => (center_x, top),
        OverlayPosition::TopRight => (right, top),
        OverlayPosition::MiddleLeft => (left, center_y),
        OverlayPosition::Center => (center_x, center_y),
        OverlayPosition::MiddleRight => (right, center_y),
        OverlayPosition::BottomLeft => (left, bottom),
        OverlayPosition::BottomCenter => (center_x, bottom),
        OverlayPosition::BottomRight => (right, bottom),
    };
    let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
}

fn show_next_overlay(app: &AppHandle) {
    let next = {
        let state = app.state::<AppState>();
        let Ok(mut overlay) = state.overlay.lock() else {
            return;
        };
        if overlay.current.is_some() {
            return;
        }
        let Some(item) = overlay.queue.pop_front() else {
            return;
        };
        overlay.current = Some(item.clone());
        item
    };

    if let Some(window) = app.get_webview_window("overlay") {
        let position = app
            .state::<AppState>()
            .overlay_position
            .lock()
            .map(|value| *value)
            .unwrap_or_default();
        position_overlay(&window, position);
        let _ = window.set_always_on_top(true);
        let _ = window.show();
        let _ = app.emit_to("overlay", "reminder-due", &next);
    }
}

fn enqueue_overlay(app: &AppHandle, state: &AppState, item: Reminder) {
    if let Ok(mut overlay) = state.overlay.lock() {
        overlay.queue.push_back(item);
    }
    show_next_overlay(app);
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum DismissAction {
    Close,
    Done,
    Snooze,
}

fn check_due(app: &AppHandle) -> Result<(), String> {
    let now = reminder::now_cn();
    let state = app.state::<AppState>();
    let active_ids: HashSet<String> = {
        let overlay = state
            .overlay
            .lock()
            .map_err(|_| "悬浮提醒状态暂时不可用".to_string())?;
        overlay
            .current
            .iter()
            .chain(overlay.queue.iter())
            .map(|item| item.id.clone())
            .collect()
    };
    let due = {
        let mut reminders = state
            .reminders
            .lock()
            .map_err(|_| "提醒状态暂时不可用".to_string())?;
        let mut due = Vec::new();
        let mut changed = false;

        for item in reminders.iter_mut() {
            if !item.enabled || active_ids.contains(&item.id) {
                continue;
            }
            let next = reminder::parse_cn_datetime(&item.next_trigger_at)?;
            if next > now {
                continue;
            }

            if item.workday_only && !calendar::is_workday(now.date_naive()) {
                reminder::reschedule_skipped(item, now)?;
                changed = true;
                continue;
            }

            due.push(item.clone());
            reminder::advance_after_trigger(item, now)?;
            changed = true;
        }

        if changed {
            persist_reminders(&state.data_file, &reminders)?;
        }
        (due, changed)
    };
    let (due, changed) = due;

    if changed {
        notify_reminders_changed(app);
    }

    if due.is_empty() {
        return Ok(());
    }

    {
        let mut overlay = state
            .overlay
            .lock()
            .map_err(|_| "悬浮提醒状态暂时不可用".to_string())?;
        for item in due {
            overlay.queue.push_back(item);
        }
    }
    show_next_overlay(app);
    Ok(())
}

fn start_scheduler(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(10));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        interval.tick().await;
        loop {
            interval.tick().await;
            if let Err(error) = check_due(&app) {
                eprintln!("提醒调度失败：{error}");
            }
        }
    });
}

fn tick_countdowns(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let now = reminder::now_cn();
    let finished_ids = {
        let mut countdowns = state
            .countdowns
            .lock()
            .map_err(|_| "倒计时状态暂时不可用".to_string())?;
        let mut finished = Vec::new();
        for item in countdowns.iter_mut() {
            if item.tick(now) {
                finished.push(item.id.clone());
            }
        }
        if finished.is_empty() {
            return Ok(());
        }
        countdown::persist_countdowns(&state.countdowns_file, &countdowns)?;
        finished
    };

    if let Some(id) = finished_ids.last().cloned() {
        {
            let mut active = state
                .active_countdown
                .lock()
                .map_err(|_| "倒计时状态暂时不可用".to_string())?;
            *active = Some(id.clone());
        }
        save_current_settings(state.inner())?;
        show_countdown_window(app);
        let active = active_countdown_snapshot(state.inner())?;
        let _ = app.emit_to("countdown", "countdown-changed", active);
        let _ = app.emit_to("countdown", "countdown-finished", id);
        let _ = app.emit_to("main", "countdowns-changed", ());
    }
    Ok(())
}

fn start_countdown_scheduler(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(200));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        interval.tick().await;
        loop {
            interval.tick().await;
            if let Err(error) = tick_countdowns(&app) {
                eprintln!("倒计时调度失败：{error}");
            }
        }
    });
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(app, "open", "打开提醒列表", true, None::<&str>)?;
    let new_item = MenuItem::with_id(app, "new", "新建提醒", true, None::<&str>)?;
    let preview_item = MenuItem::with_id(app, "preview", "测试悬浮提醒", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出 Taskcat", true, None::<&str>)?;
    let menu = Menu::new(app)?;
    menu.append(&open_item)?;
    menu.append(&new_item)?;
    menu.append(&preview_item)?;
    menu.append(&separator)?;
    menu.append(&quit_item)?;

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("Taskcat")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main_window(app),
            "new" => {
                show_main_window(app);
                let _ = app.emit_to("main", "request-new-reminder", ());
            }
            "preview" => {
                let state = app.state::<AppState>();
                let preview = reminder::preview_copy(None);
                enqueue_overlay(app, state.inner(), preview);
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

#[tauri::command]
fn list_reminders(state: State<AppState>) -> Result<Vec<Reminder>, String> {
    state
        .reminders
        .lock()
        .map(|items| items.clone())
        .map_err(|_| "提醒状态暂时不可用".to_string())
}

#[tauri::command]
fn calendar_info() -> calendar::CalendarInfo {
    let today: NaiveDate = reminder::now_cn().date_naive();
    calendar::info(today)
}

#[tauri::command]
fn get_overlay_position(state: State<AppState>) -> Result<OverlayPosition, String> {
    state
        .overlay_position
        .lock()
        .map(|value| *value)
        .map_err(|_| "显示位置设置暂时不可用".to_string())
}

#[tauri::command]
fn set_overlay_position(
    position: OverlayPosition,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    {
        let mut current = state
            .overlay_position
            .lock()
            .map_err(|_| "显示位置设置暂时不可用".to_string())?;
        *current = position;
    }
    save_current_settings(state.inner())?;
    if let Some(window) = app.get_webview_window("overlay") {
        position_overlay(&window, position);
    }
    Ok(())
}

#[tauri::command]
fn get_volume(state: State<AppState>) -> Result<u8, String> {
    state
        .volume
        .lock()
        .map(|value| *value)
        .map_err(|_| "提示音音量设置暂时不可用".to_string())
}

#[tauri::command]
fn get_snooze_minutes(state: State<AppState>) -> Result<u32, String> {
    state
        .snooze_minutes
        .lock()
        .map(|value| *value)
        .map_err(|_| "稍后提醒时间设置暂时不可用".to_string())
}

#[tauri::command]
fn set_snooze_minutes(
    minutes: u32,
    app: AppHandle,
    state: State<AppState>,
) -> Result<u32, String> {
    if !(MIN_SNOOZE_MINUTES..=MAX_SNOOZE_MINUTES).contains(&minutes) {
        return Err(format!(
            "稍后提醒时间需在 {MIN_SNOOZE_MINUTES} 到 {MAX_SNOOZE_MINUTES} 分钟之间"
        ));
    }
    {
        let mut current = state
            .snooze_minutes
            .lock()
            .map_err(|_| "稍后提醒时间设置暂时不可用".to_string())?;
        *current = minutes;
    }
    save_current_settings(state.inner())?;
    let _ = app.emit_to("overlay", "snooze-minutes-changed", minutes);
    Ok(minutes)
}

#[tauri::command]
fn get_autostart(app: AppHandle) -> Result<bool, String> {    app.autolaunch()
        .is_enabled()
        .map_err(|error| format!("无法读取开机启动设置：{error}"))
}

#[tauri::command]
fn set_autostart(enabled: bool, app: AppHandle) -> Result<bool, String> {
    let autolaunch = app.autolaunch();
    if enabled {
        autolaunch
            .enable()
            .map_err(|error| format!("无法开启开机启动：{error}"))?;
    } else {
        autolaunch
            .disable()
            .map_err(|error| format!("无法关闭开机启动：{error}"))?;
    }
    autolaunch
        .is_enabled()
        .map_err(|error| format!("无法确认开机启动设置：{error}"))
}

#[tauri::command]
fn set_volume(volume: u8, app: AppHandle, state: State<AppState>) -> Result<u8, String> {
    let value = volume.min(100);
    {
        let mut current = state
            .volume
            .lock()
            .map_err(|_| "提示音音量设置暂时不可用".to_string())?;
        *current = value;
    }
    save_current_settings(state.inner())?;
    let _ = app.emit_to("overlay", "volume-changed", value);
    let _ = app.emit_to("countdown", "volume-changed", value);
    Ok(value)
}

#[tauri::command]
fn list_countdowns(state: State<AppState>) -> Result<Vec<Countdown>, String> {
    state
        .countdowns
        .lock()
        .map(|items| items.clone())
        .map_err(|_| "倒计时状态暂时不可用".to_string())
}

#[tauri::command]
fn get_active_countdown(state: State<AppState>) -> Result<Option<Countdown>, String> {
    active_countdown_snapshot(state.inner())
}

#[tauri::command]
fn create_countdown(
    title: String,
    duration_seconds: i64,
    app: AppHandle,
    state: State<AppState>,
) -> Result<Countdown, String> {
    if !(1..=countdown::MAX_DURATION_SECONDS).contains(&duration_seconds) {
        return Err("倒计时时长需在 1 秒到 99 小时 59 分 59 秒之间".to_string());
    }
    let title: String = title.trim().chars().take(60).collect();
    let title = if title.is_empty() {
        "倒计时".to_string()
    } else {
        title
    };
    let now = reminder::now_cn();
    let created = Countdown::new(
        uuid::Uuid::new_v4().to_string(),
        title,
        duration_seconds,
        now,
    );
    {
        let mut countdowns = state
            .countdowns
            .lock()
            .map_err(|_| "倒计时状态暂时不可用".to_string())?;
        countdowns.push(created.clone());
        countdown::persist_countdowns(&state.countdowns_file, &countdowns)?;
    }
    {
        let mut active = state
            .active_countdown
            .lock()
            .map_err(|_| "倒计时状态暂时不可用".to_string())?;
        *active = Some(created.id.clone());
    }
    save_current_settings(state.inner())?;
    broadcast_countdowns(&app, state.inner())?;
    show_countdown_window(&app);
    Ok(created)
}

#[tauri::command]
fn update_countdown(
    id: String,
    title: String,
    duration_seconds: i64,
    app: AppHandle,
    state: State<AppState>,
) -> Result<Countdown, String> {
    if !(1..=countdown::MAX_DURATION_SECONDS).contains(&duration_seconds) {
        return Err("倒计时时长需在 1 秒到 99 小时 59 分 59 秒之间".to_string());
    }
    let title: String = title.trim().chars().take(60).collect();
    let title = if title.is_empty() {
        "倒计时".to_string()
    } else {
        title
    };
    let updated = {
        let mut countdowns = state
            .countdowns
            .lock()
            .map_err(|_| "倒计时状态暂时不可用".to_string())?;
        let item = countdowns
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or_else(|| "倒计时不存在".to_string())?;
        item.update(title, duration_seconds);
        let updated = item.clone();
        countdown::persist_countdowns(&state.countdowns_file, &countdowns)?;
        updated
    };
    broadcast_countdowns(&app, state.inner())?;
    Ok(updated)
}

#[tauri::command]
fn start_countdown(
    id: String,
    app: AppHandle,
    state: State<AppState>,
) -> Result<Countdown, String> {
    let now = reminder::now_cn();
    let updated = {
        let mut countdowns = state
            .countdowns
            .lock()
            .map_err(|_| "倒计时状态暂时不可用".to_string())?;
        let item = countdowns
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or_else(|| "倒计时不存在".to_string())?;
        item.start(now);
        let updated = item.clone();
        countdown::persist_countdowns(&state.countdowns_file, &countdowns)?;
        updated
    };
    {
        let mut active = state
            .active_countdown
            .lock()
            .map_err(|_| "倒计时状态暂时不可用".to_string())?;
        *active = Some(id);
    }
    save_current_settings(state.inner())?;
    broadcast_countdowns(&app, state.inner())?;
    show_countdown_window(&app);
    Ok(updated)
}

#[tauri::command]
fn pause_countdown(
    id: String,
    app: AppHandle,
    state: State<AppState>,
) -> Result<Countdown, String> {
    let now = reminder::now_cn();
    let updated = {
        let mut countdowns = state
            .countdowns
            .lock()
            .map_err(|_| "倒计时状态暂时不可用".to_string())?;
        let item = countdowns
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or_else(|| "倒计时不存在".to_string())?;
        item.pause(now);
        let updated = item.clone();
        countdown::persist_countdowns(&state.countdowns_file, &countdowns)?;
        updated
    };
    broadcast_countdowns(&app, state.inner())?;
    Ok(updated)
}

#[tauri::command]
fn reset_countdown(
    id: String,
    app: AppHandle,
    state: State<AppState>,
) -> Result<Countdown, String> {
    let updated = {
        let mut countdowns = state
            .countdowns
            .lock()
            .map_err(|_| "倒计时状态暂时不可用".to_string())?;
        let item = countdowns
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or_else(|| "倒计时不存在".to_string())?;
        item.reset();
        let updated = item.clone();
        countdown::persist_countdowns(&state.countdowns_file, &countdowns)?;
        updated
    };
    broadcast_countdowns(&app, state.inner())?;
    Ok(updated)
}

#[tauri::command]
fn delete_countdown(
    id: String,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    let mut removed_active = false;
    {
        let mut countdowns = state
            .countdowns
            .lock()
            .map_err(|_| "倒计时状态暂时不可用".to_string())?;
        let before = countdowns.len();
        countdowns.retain(|item| item.id != id);
        if countdowns.len() == before {
            return Err("倒计时不存在".to_string());
        }
        countdown::persist_countdowns(&state.countdowns_file, &countdowns)?;
    }
    {
        let mut active = state
            .active_countdown
            .lock()
            .map_err(|_| "倒计时状态暂时不可用".to_string())?;
        if active.as_deref() == Some(id.as_str()) {
            *active = None;
            removed_active = true;
        }
    }
    if removed_active {
        save_current_settings(state.inner())?;
        hide_countdown_widget_window(&app);
    }
    broadcast_countdowns(&app, state.inner())?;
    Ok(())
}

#[tauri::command]
fn activate_countdown(
    id: String,
    app: AppHandle,
    state: State<AppState>,
) -> Result<Countdown, String> {
    let updated = {
        let countdowns = state
            .countdowns
            .lock()
            .map_err(|_| "倒计时状态暂时不可用".to_string())?;
        countdowns
            .iter()
            .find(|item| item.id == id)
            .cloned()
            .ok_or_else(|| "倒计时不存在".to_string())?
    };
    {
        let mut active = state
            .active_countdown
            .lock()
            .map_err(|_| "倒计时状态暂时不可用".to_string())?;
        *active = Some(id);
    }
    save_current_settings(state.inner())?;
    broadcast_countdowns(&app, state.inner())?;
    show_countdown_window(&app);
    Ok(updated)
}

#[tauri::command]
fn hide_countdown_window(app: AppHandle) {
    hide_countdown_widget_window(&app);
}

#[tauri::command]
fn get_countdown_collapsed(state: State<AppState>) -> Result<bool, String> {
    state
        .countdown_window
        .lock()
        .map(|ws| ws.collapsed)
        .map_err(|_| "倒计时悬浮窗状态暂时不可用".to_string())
}

#[tauri::command]
fn expand_countdown_window(app: AppHandle) {
    set_countdown_expanded(&app);
}

#[tauri::command]
fn collapse_countdown_manually(app: AppHandle) {
    let Some(window) = app.get_webview_window("countdown") else {
        return;
    };
    if !window.is_visible().unwrap_or(false) {
        return;
    }
    let (Ok(pos), Ok(size), Ok(Some(monitor))) =
        (window.outer_position(), window.outer_size(), window.current_monitor())
    else {
        return;
    };
    let scale = monitor.scale_factor();
    let new_size = (COUNTDOWN_COLLAPSED_SIZE * scale).round().max(1.0) as u32;
    let (wx, wy, ww, wh) = work_area_origin_size(&monitor);
    let center_x = pos.x + size.width as i32 / 2;
    let center_y = pos.y + size.height as i32 / 2;
    let max_x = (wx + ww - new_size as i32).max(wx);
    let max_y = (wy + wh - new_size as i32).max(wy);
    let raw_x = center_x - new_size as i32 / 2;
    let raw_y = center_y - new_size as i32 / 2;
    let threshold = (COUNTDOWN_ICON_SNAP_DISTANCE * scale).round() as i32;

    // 若原悬浮窗位于桌面边缘附近，小圆图标自动吸附贴到工作区边缘；否则留在原位置附近
    let left_gap = pos.x - wx;
    let right_gap = wx + ww - (pos.x + size.width as i32);
    let top_gap = pos.y - wy;
    let bottom_gap = wy + wh - (pos.y + size.height as i32);
    let new_x = if left_gap <= threshold && left_gap <= right_gap {
        wx
    } else if right_gap <= threshold {
        max_x
    } else {
        raw_x.clamp(wx, max_x)
    };
    let new_y = if top_gap <= threshold && top_gap <= bottom_gap {
        wy
    } else if bottom_gap <= threshold {
        max_y
    } else {
        raw_y.clamp(wy, max_y)
    };

    {
        let state = app.state::<AppState>();
        let Ok(mut ws) = state.countdown_window.lock() else {
            return;
        };
        ws.collapsed = true;
    }

    let _ = window.set_size(tauri::PhysicalSize::new(new_size, new_size));
    let _ = window.set_position(tauri::PhysicalPosition::new(new_x, new_y));
    let _ = window.set_always_on_top(true);
    emit_countdown_collapsed(&app, true);
}

#[tauri::command]
fn move_countdown_icon(dx: f64, dy: f64, app: AppHandle) {
    let Some(window) = app.get_webview_window("countdown") else {
        return;
    };
    if let (Ok(pos), Ok(size), Ok(Some(monitor))) =
        (window.outer_position(), window.outer_size(), window.current_monitor())
    {
        let (wx, wy, ww, wh) = work_area_origin_size(&monitor);
        let max_x = (wx + ww - size.width as i32).max(wx);
        let max_y = (wy + wh - size.height as i32).max(wy);
        let x = (pos.x + dx.round() as i32).clamp(wx, max_x);
        let y = (pos.y + dy.round() as i32).clamp(wy, max_y);
        let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
    }
}

#[tauri::command]
fn finish_countdown_icon_drag(app: AppHandle) {
    let Some(window) = app.get_webview_window("countdown") else {
        return;
    };
    let (Ok(pos), Ok(size), Ok(Some(monitor))) =
        (window.outer_position(), window.outer_size(), window.current_monitor())
    else {
        return;
    };
    let scale = monitor.scale_factor();
    let (wx, wy, ww, wh) = work_area_origin_size(&monitor);
    let max_x = (wx + ww - size.width as i32).max(wx);
    let max_y = (wy + wh - size.height as i32).max(wy);
    let x = snap_icon_axis(pos.x, wx, max_x, scale);
    let y = snap_icon_axis(pos.y, wy, max_y, scale);
    let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
}

#[tauri::command]
fn save_reminder(input: ReminderInput, state: State<AppState>) -> Result<Reminder, String> {
    let now = reminder::now_cn();
    let mut reminders = state
        .reminders
        .lock()
        .map_err(|_| "提醒状态暂时不可用".to_string())?;

    if let Some(id) = input.id.as_deref() {
        let index = reminders.iter().position(|item| item.id == id);
        let Some(index) = index else {
            return Err("要编辑的提醒不存在".to_string());
        };
        let existing = reminders[index].clone();
        let updated = reminder::from_input(&input, Some(&existing), now)?;
        reminders[index] = updated.clone();
        persist_reminders(&state.data_file, &reminders)?;
        Ok(updated)
    } else {
        let created = reminder::from_input(&input, None, now)?;
        reminders.push(created.clone());
        persist_reminders(&state.data_file, &reminders)?;
        Ok(created)
    }
}

#[tauri::command]
fn set_reminder_enabled(
    id: String,
    enabled: bool,
    state: State<AppState>,
) -> Result<Reminder, String> {
    let now = reminder::now_cn();
    let mut reminders = state
        .reminders
        .lock()
        .map_err(|_| "提醒状态暂时不可用".to_string())?;
    let item = reminders
        .iter_mut()
        .find(|item| item.id == id)
        .ok_or_else(|| "提醒不存在".to_string())?;

    if enabled && !item.enabled {
        reminder::refresh_if_past(item, now)?;
    }
    item.enabled = enabled;
    let updated = item.clone();
    persist_reminders(&state.data_file, &reminders)?;
    Ok(updated)
}

#[tauri::command]
fn skip_reminder(
    id: String,
    app: AppHandle,
    state: State<AppState>,
) -> Result<Reminder, String> {
    let now = reminder::now_cn();
    let updated = {
        let mut reminders = state
            .reminders
            .lock()
            .map_err(|_| "提醒状态暂时不可用".to_string())?;
        let item = reminders
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or_else(|| "提醒不存在".to_string())?;
        if !item.enabled {
            return Err("这条提醒已经暂停，无需跳过".to_string());
        }
        reminder::skip_next(item, now)?;
        let updated = item.clone();
        persist_reminders(&state.data_file, &reminders)?;
        updated
    };
    notify_reminders_changed(&app);

    let purge_overlay = {
        let mut overlay = state
            .overlay
            .lock()
            .map_err(|_| "悬浮提醒状态暂时不可用".to_string())?;
        overlay.queue.retain(|item| item.id != id);
        if overlay.current.as_ref().map(|item| item.id.as_str()) == Some(id.as_str()) {
            overlay.current = None;
            let should_show_next = !overlay.queue.is_empty();
            drop(overlay);
            Some(should_show_next)
        } else {
            None
        }
    };
    if let Some(should_show_next) = purge_overlay {
        if should_show_next {
            show_next_overlay(&app);
        } else {
            hide_overlay(&app);
        }
    }
    Ok(updated)
}

#[tauri::command]
fn reorder_reminders(
    ids: Vec<String>,
    state: State<AppState>,
) -> Result<Vec<Reminder>, String> {
    let mut reminders = state
        .reminders
        .lock()
        .map_err(|_| "提醒状态暂时不可用".to_string())?;
    let mut reordered: Vec<Reminder> = Vec::with_capacity(reminders.len());
    for id in ids {
        if let Some(index) = reminders.iter().position(|item| item.id == id) {
            reordered.push(reminders.remove(index));
        }
    }
    reordered.append(&mut reminders);
    persist_reminders(&state.data_file, &reordered)?;
    *reminders = reordered.clone();
    Ok(reordered)
}

#[tauri::command]
fn delete_reminder(id: String, app: AppHandle, state: State<AppState>) -> Result<(), String> {
    {
        let mut reminders = state
            .reminders
            .lock()
            .map_err(|_| "提醒状态暂时不可用".to_string())?;
        let before = reminders.len();
        reminders.retain(|item| item.id != id);
        if reminders.len() != before {
            persist_reminders(&state.data_file, &reminders)?;
        }
    }
    notify_reminders_changed(&app);

    let should_show_next = {
        let mut overlay = state
            .overlay
            .lock()
            .map_err(|_| "悬浮提醒状态暂时不可用".to_string())?;
        overlay.queue.retain(|item| item.id != id);
        if overlay.current.as_ref().map(|item| item.id.as_str()) == Some(id.as_str()) {
            overlay.current = None;
            let should_show_next = !overlay.queue.is_empty();
            drop(overlay);
            (true, should_show_next)
        } else {
            (false, false)
        }
    };

    if should_show_next.0 {
        if should_show_next.1 {
            show_next_overlay(&app);
        } else {
            hide_overlay(&app);
        }
    }
    Ok(())
}

#[tauri::command]
fn preview_reminder(
    id: Option<String>,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    let source = if let Some(id) = id.as_deref() {
        let reminders = state
            .reminders
            .lock()
            .map_err(|_| "提醒状态暂时不可用".to_string())?;
        Some(
            reminders
                .iter()
                .find(|item| item.id == id)
                .cloned()
                .ok_or_else(|| "提醒不存在".to_string())?,
        )
    } else {
        None
    };
    let preview = reminder::preview_copy(source.as_ref());
    enqueue_overlay(&app, state.inner(), preview);
    Ok(())
}

#[tauri::command]
fn set_overlay_hit_rects(
    rects: Vec<[f64; 4]>,
    state: State<AppState>,
) -> Result<(), String> {
    let mut current = state
        .overlay_hit_rects
        .lock()
        .map_err(|_| "悬浮提醒点击区域暂时不可用".to_string())?;
    *current = rects;
    Ok(())
}

/// 轮询全局鼠标位置：仅当指针位于悬浮窗内可见卡片/小猫区域时接收鼠标事件，
/// 其余透明区域通过 `set_ignore_cursor_events(true)` 让点击穿透到桌面。
fn start_overlay_hit_test(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(30));
        let Some(window) = app.get_webview_window("overlay") else {
            continue;
        };
        if !window.is_visible().unwrap_or(false) {
            continue;
        }
        let (Ok(origin), Ok(cursor)) = (window.outer_position(), window.cursor_position())
        else {
            continue;
        };
        let scale = window.scale_factor().unwrap_or(1.0);
        let x = (cursor.x - origin.x as f64) / scale;
        let y = (cursor.y - origin.y as f64) / scale;
        let over_interactive = app
            .state::<AppState>()
            .overlay_hit_rects
            .lock()
            .map(|rects| {
                rects
                    .iter()
                    .any(|r| x >= r[0] && y >= r[1] && x <= r[2] && y <= r[3])
            })
            .unwrap_or(false);
        let _ = window.set_ignore_cursor_events(!over_interactive);
    });
}

#[tauri::command]
fn get_active_overlay(state: State<AppState>) -> Result<Option<Reminder>, String> {
    let overlay = state
        .overlay
        .lock()
        .map_err(|_| "悬浮提醒状态暂时不可用".to_string())?;
    Ok(overlay.current.clone())
}

#[tauri::command]
fn open_main_window(app: AppHandle) {
    show_main_window(&app);
}

#[tauri::command]
fn dismiss_overlay(
    id: String,
    action: Option<DismissAction>,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    let (should_show_next, current) = {
        let mut overlay = state
            .overlay
            .lock()
            .map_err(|_| "悬浮提醒状态暂时不可用".to_string())?;
        let Some(current) = overlay.current.as_ref() else {
            return Ok(());
        };
        if current.id != id {
            return Ok(());
        }
        let current = overlay.current.take().expect("checked current");
        let should_show_next = !overlay.queue.is_empty();
        (should_show_next, current)
    };

    let action = action.unwrap_or(DismissAction::Close);
    if !current.id.starts_with("preview-") {
        let now = reminder::now_cn();
        let snooze_minutes = *state
            .snooze_minutes
            .lock()
            .map_err(|_| "稍后提醒时间设置暂时不可用".to_string())?;
        let mut reminders = state
            .reminders
            .lock()
            .map_err(|_| "提醒状态暂时不可用".to_string())?;
        let mut changed = false;

        match action {
            DismissAction::Snooze => {
                if let Some(item) = reminders.iter_mut().find(|item| item.id == current.id) {
                    reminder::snooze(item, now, snooze_minutes as i64);
                    changed = true;
                }
            }
            DismissAction::Done => {
                if current.auto_delete {
                    let before = reminders.len();
                    reminders.retain(|item| item.id != current.id);
                    changed = reminders.len() != before;
                } else if let Some(item) = reminders.iter_mut().find(|item| item.id == current.id) {
                    reminder::complete_for_today(item, now)?;
                    changed = true;
                }
            }
            DismissAction::Close => {
                if current.auto_delete {
                    let before = reminders.len();
                    reminders.retain(|item| item.id != current.id);
                    changed = reminders.len() != before;
                } else if let Some(item) = reminders.iter_mut().find(|item| item.id == current.id) {
                    changed = reminder::restart_interval(item, now)?;
                }
            }
        }

        if changed {
            persist_reminders(&state.data_file, &reminders)?;
        }
    }
    notify_reminders_changed(&app);

    if should_show_next {
        show_next_overlay(&app);
    } else {
        hide_overlay(&app);
    }
    Ok(())
}

#[tauri::command]
fn list_calendar_overrides() -> Vec<calendar::CalendarOverride> {
    calendar::list_overrides()
}

#[tauri::command]
fn calendar_day(date: String) -> Result<calendar::DayStatus, String> {
    calendar::day_status(&date)
}

fn refresh_reminders_for_calendar(state: &AppState) -> Result<(), String> {
    let now = reminder::now_cn();
    let mut reminders = state
        .reminders
        .lock()
        .map_err(|_| "提醒状态暂时不可用".to_string())?;
    let mut changed = false;
    for item in reminders.iter_mut() {
        if reminder::refresh_for_calendar(item, now)? {
            changed = true;
        }
    }
    if changed {
        persist_reminders(&state.data_file, &reminders)?;
    }
    Ok(())
}

fn persist_and_apply_overrides(
    entries: Vec<calendar::CalendarOverride>,
    state: &AppState,
) -> Result<Vec<calendar::CalendarOverride>, String> {
    persist_calendar_overrides(&state.overrides_file, &entries)?;
    calendar::set_overrides(entries.clone());
    refresh_reminders_for_calendar(state)?;
    Ok(entries)
}

#[tauri::command]
fn save_calendar_override(
    date: String,
    kind: calendar::OverrideKind,
    state: State<AppState>,
) -> Result<Vec<calendar::CalendarOverride>, String> {
    let date = calendar::normalize_date(&date)?;
    let mut entries = calendar::list_overrides();
    entries.retain(|entry| entry.date != date);
    entries.push(calendar::CalendarOverride { date, kind });
    entries.sort_by(|left, right| left.date.cmp(&right.date));
    persist_and_apply_overrides(entries, state.inner())
}

#[tauri::command]
fn delete_calendar_override(
    date: String,
    state: State<AppState>,
) -> Result<Vec<calendar::CalendarOverride>, String> {
    let date = calendar::normalize_date(&date)?;
    let mut entries = calendar::list_overrides();
    entries.retain(|entry| entry.date != date);
    persist_and_apply_overrides(entries, state.inner())
}

#[tauri::command]
fn import_calendar_overrides(
    holidays: String,
    workdays: String,
    state: State<AppState>,
) -> Result<CalendarImportResult, String> {
    let holiday_dates = calendar::parse_date_lines(&holidays)?;
    let workday_dates = calendar::parse_date_lines(&workdays)?;
    if holiday_dates.is_empty() && workday_dates.is_empty() {
        return Err("两栏都是空的，请先粘贴日期".to_string());
    }
    for date in &holiday_dates {
        if workday_dates.contains(date) {
            return Err(format!("{date} 同时出现在放假和调休里，请检查一下"));
        }
    }

    let mut entries = calendar::list_overrides();
    entries.retain(|entry| {
        !holiday_dates.contains(&entry.date) && !workday_dates.contains(&entry.date)
    });
    let holiday_count = holiday_dates.len();
    let workday_count = workday_dates.len();
    for date in holiday_dates {
        entries.push(calendar::CalendarOverride {
            date,
            kind: calendar::OverrideKind::Holiday,
        });
    }
    for date in workday_dates {
        entries.push(calendar::CalendarOverride {
            date,
            kind: calendar::OverrideKind::Workday,
        });
    }
    entries.sort_by(|left, right| left.date.cmp(&right.date));
    let entries = persist_and_apply_overrides(entries, state.inner())?;
    Ok(CalendarImportResult {
        entries,
        holiday_count,
        workday_count,
    })
}

pub fn run() {
    let data_file = app_data_file();
    if let Some(parent) = data_file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let reminders = load_reminders(&data_file).unwrap_or_else(|error| {
        eprintln!("无法读取提醒数据：{error}");
        let backup = data_file.with_extension("json.broken");
        let _ = std::fs::rename(&data_file, backup);
        Vec::new()
    });
    let settings_file = data_file.with_file_name("settings.json");
    let settings = load_settings(&settings_file).unwrap_or_else(|error| {
        eprintln!("无法读取设置：{error}");
        let backup = settings_file.with_extension("json.broken");
        let _ = std::fs::rename(&settings_file, backup);
        SettingsFile::default()
    });
    let overrides_file = data_file.with_file_name("calendar-overrides.json");
    let overrides = load_calendar_overrides(&overrides_file).unwrap_or_else(|error| {
        eprintln!("无法读取假期设置：{error}");
        let backup = overrides_file.with_extension("json.broken");
        let _ = std::fs::rename(&overrides_file, backup);
        Vec::new()
    });
    calendar::set_overrides(overrides);

    let countdowns_file = data_file.with_file_name("countdowns.json");
    let countdowns = countdown::load_countdowns(&countdowns_file).unwrap_or_else(|error| {
        eprintln!("无法读取倒计时数据：{error}");
        let backup = countdowns_file.with_extension("json.broken");
        let _ = std::fs::rename(&countdowns_file, backup);
        Vec::new()
    });
    let active_countdown_id = settings
        .active_countdown_id
        .filter(|id| countdowns.iter().any(|item| &item.id == id));

    tauri::Builder::default()
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_opener::init())
        .manage(AppState {
            reminders: Mutex::new(reminders),
            overlay: Mutex::new(OverlayState::default()),
            data_file,
            settings_file,
            overrides_file,
            overlay_position: Mutex::new(settings.overlay_position),
            volume: Mutex::new(settings.volume.min(100)),
            snooze_minutes: Mutex::new(
                settings
                    .snooze_minutes
                    .clamp(MIN_SNOOZE_MINUTES, MAX_SNOOZE_MINUTES),
            ),
            countdowns: Mutex::new(countdowns),
            countdowns_file,
            active_countdown: Mutex::new(active_countdown_id),
            countdown_window: Mutex::new(CountdownWindowState::default()),
            overlay_hit_rects: Mutex::new(Vec::new()),
        })
        .setup(|app| {
            setup_tray(app.handle())?;

            if let Some(main_window) = app.get_webview_window("main") {
                let window_to_hide = main_window.clone();
                main_window.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = window_to_hide.hide();
                    }
                });
            }

            start_scheduler(app.handle().clone());
            start_countdown_scheduler(app.handle().clone());
            start_overlay_hit_test(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_reminders,
            calendar_info,
            list_calendar_overrides,
            calendar_day,
            save_calendar_override,
            delete_calendar_override,
            import_calendar_overrides,
            get_overlay_position,
            set_overlay_position,
            get_volume,
            set_volume,
            get_snooze_minutes,
            set_snooze_minutes,
            get_autostart,
            set_autostart,
            save_reminder,
            set_reminder_enabled,
            skip_reminder,
            reorder_reminders,
            delete_reminder,
            preview_reminder,
            get_active_overlay,
            open_main_window,
            dismiss_overlay,
            set_overlay_hit_rects,
            list_countdowns,
            get_active_countdown,
            create_countdown,
            update_countdown,
            start_countdown,
            pause_countdown,
            reset_countdown,
            delete_countdown,
            activate_countdown,
            hide_countdown_window,
            get_countdown_collapsed,
            expand_countdown_window,
            collapse_countdown_manually,
            move_countdown_icon,
            finish_countdown_icon_drag
        ])
        .run(tauri::generate_context!())
        .expect("error while running Taskcat");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reminders_keep_user_order_on_save() {
        let dir = std::env::temp_dir().join(format!(
            "taskcat-order-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir should be writable");
        let path = dir.join("reminders.json");
        let make = |id: &str, title: &str| Reminder {
            id: id.to_string(),
            title: title.to_string(),
            message: String::new(),
            enabled: true,
            repeat: reminder::RepeatKind::Daily,
            scheduled_at: None,
            time_of_day: Some("09:00".to_string()),
            interval_minutes: None,
            interval_start_at: None,
            workday_only: false,
            next_trigger_at: "2026-10-27T09:00:00+08:00".to_string(),
            last_triggered_at: None,
            created_at: "2026-10-26T09:00:00+08:00".to_string(),
            auto_delete: false,
        };
        let items = vec![make("b", "第二个"), make("a", "第一个")];
        persist_reminders(&path, &items).expect("reminders should be saved");
        let loaded = load_reminders(&path).expect("reminders should be loaded");
        assert_eq!(
            loaded.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
            vec!["b", "a"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn calendar_override_file_round_trip() {
        let dir = std::env::temp_dir().join(format!(
            "taskcat-overrides-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir should be writable");
        let path = dir.join("calendar-overrides.json");
        let entries = vec![
            calendar::CalendarOverride {
                date: "2027-01-01".to_string(),
                kind: calendar::OverrideKind::Holiday,
            },
            calendar::CalendarOverride {
                date: "2027-01-09".to_string(),
                kind: calendar::OverrideKind::Workday,
            },
        ];
        persist_calendar_overrides(&path, &entries).expect("overrides should be saved");
        let loaded = load_calendar_overrides(&path).expect("overrides should be loaded");
        assert_eq!(loaded, entries);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
