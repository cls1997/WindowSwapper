#![windows_subsystem = "windows"]

mod config;
mod display;
mod settings;
mod update;
mod window;

use anyhow::{Context, Result, ensure};
use config::{Config, Rules, message};
use settings::Settings;
use std::{
    io::ErrorKind,
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::PathBuf,
};
use tray_icon::{
    Icon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuItem},
};
use windows::{
    Win32::{
        Foundation::*,
        System::Threading::CreateMutexW,
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

const TRAY_EVENT: u32 = WM_APP + 3;
const SWAP: usize = 1;
const SETTINGS: usize = 2;
const RELOAD: usize = 3;
const EXIT: usize = 4;
const UPDATE: usize = 5;
const KEY_IDS: [i32; 2] = [1, 2];

fn claim_instance(name: PCWSTR) -> Result<Option<OwnedHandle>> {
    unsafe {
        SetLastError(ERROR_SUCCESS);
        let handle =
            CreateMutexW(None, false, name).context("无法检查 WindowSwapper 是否已运行")?;
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        let handle = OwnedHandle::from_raw_handle(handle.0);
        Ok((!exists).then_some(handle))
    }
}

struct RegisteredKey {
    id: i32,
    codes: (HOT_KEY_MODIFIERS, u32),
}

impl RegisteredKey {
    fn register(id: i32, hotkey: &config::Hotkey) -> Result<Self> {
        let codes = hotkey.codes()?;
        unsafe { RegisterHotKey(None, id, codes.0, codes.1) }
            .with_context(|| format!("无法注册 {}，请检查是否已被占用。", hotkey.label()))?;
        Ok(Self { id, codes })
    }
}

impl Drop for RegisteredKey {
    fn drop(&mut self) {
        unsafe {
            let _ = UnregisterHotKey(None, self.id);
        }
    }
}

struct App {
    path: PathBuf,
    active: Config,
    rules: Rules,
    key: Option<RegisteredKey>,
    settings: Option<Settings>,
}

impl App {
    fn owner(&self) -> HWND {
        self.settings.as_ref().map_or(HWND::default(), |s| s.hwnd)
    }

    fn apply(&mut self, next: Config, save: bool) -> Result<()> {
        let rules = next.validate()?;
        if save {
            display::pair(&display::enumerate()?, &next.screens)?;
        }
        let codes = next.hotkey.codes()?;
        let replacement = if self.key.as_ref().is_some_and(|key| key.codes == codes) {
            None
        } else {
            let id = if self.key.as_ref().is_some_and(|key| key.id == KEY_IDS[0]) {
                KEY_IDS[1]
            } else {
                KEY_IDS[0]
            };
            Some(RegisteredKey::register(id, &next.hotkey)?)
        };
        if save {
            config::save(&self.path, &next)?;
        }
        if let Some(key) = replacement {
            self.key = Some(key);
        }
        self.active = next;
        self.rules = rules;
        Ok(())
    }

    fn open_settings(&mut self) -> Result<()> {
        if let Some(settings) = &self.settings {
            settings.focus();
        } else {
            self.settings = Some(Settings::open(&self.active, display::enumerate()?)?);
        }
        Ok(())
    }

    fn swap(&self) -> Result<()> {
        let displays = display::enumerate()?;
        let pair = display::pair(&displays, &self.active.screens)?;
        let moves = window::plan(&self.rules, pair, self.active.screens.swap_all_matching)?;
        let warnings: Vec<_> = moves.iter().filter_map(window::Move::warning).collect();
        if !warnings.is_empty() {
            let summary = format!(
                "以下窗口放不进目标工作区，需要缩小。\n\n{}\n\n是否继续交换？",
                warnings.join("\n")
            );
            if message(
                self.owner(),
                &summary,
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_SETFOREGROUND,
            ) != IDYES
            {
                return Ok(());
            }
            let refreshed = display::enumerate()?;
            let current = display::pair(&refreshed, &self.active.screens)?;
            ensure!(
                pair.iter().zip(current).all(|(a, b)| a.handle == b.handle
                    && same_rect(a.bounds, b.bounds)
                    && same_rect(a.work, b.work)
                    && a.dpi == b.dpi),
                "屏幕布局已改变，请重新执行交换。"
            );
        }
        let errors: Vec<_> = moves
            .iter()
            .filter_map(|m| m.apply().err().map(|err| format!("{}：{err:#}", m.title())))
            .collect();
        ensure!(
            errors.is_empty(),
            "部分窗口未能按计划移动。\n\n{}",
            errors.join("\n")
        );
        Ok(())
    }

    fn preview(&mut self) -> Result<()> {
        let settings = self.settings.as_mut().context("设置窗口已关闭")?;
        let config = settings.read()?;
        let rules = config.validate()?;
        let displays = display::enumerate()?;
        let pair = display::pair(&displays, &config.screens)?;
        let moves = window::plan(&rules, pair, config.screens.swap_all_matching)?;
        let preview = if moves.is_empty() {
            "当前没有会被移动的窗口。".to_owned()
        } else {
            moves
                .iter()
                .map(window::Move::preview_line)
                .collect::<Vec<_>>()
                .join("\r\n\r\n")
        };
        settings.show_preview(&preview)
    }
}

fn same_rect(a: RECT, b: RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}

fn icon() -> Result<Icon> {
    let mut rgba = vec![0; 32 * 32 * 4];
    for y in 4usize..28 {
        for x in 2usize..30 {
            let border = x <= 4 || x >= 27 || y <= 6 || y >= 24;
            let arrow = ((10..=22).contains(&x) && (y == 12 || y == 19))
                || ((20..=24).contains(&x) && x + y == 35)
                || ((20..=24).contains(&x) && x == y + 11)
                || ((8..=12).contains(&x) && x + y == 27)
                || ((8..=12).contains(&x) && y == x + 11);
            let color = if border || arrow {
                [237, 249, 255, 255]
            } else {
                [18, 87, 126, 255]
            };
            let index = (y * 32 + x) * 4;
            rgba[index..index + 4].copy_from_slice(&color);
        }
    }
    Ok(Icon::from_rgba(rgba, 32, 32)?)
}

fn run() -> Result<()> {
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_err() {
            ensure!(
                AreDpiAwarenessContextsEqual(
                    GetThreadDpiAwarenessContext(),
                    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
                )
                .as_bool(),
                "无法启用每显示器 DPI 感知。"
            );
        }
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
    }
    let Some(_instance) = claim_instance(w!(
        r"Local\WindowSwapper.589c81b3-593b-47f6-9348-1a7fd1ef04c8"
    ))?
    else {
        message(
            HWND::default(),
            "WindowSwapper 已在运行，只能启动一个实例。",
            MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND,
        );
        return Ok(());
    };
    let menu = Menu::new();
    let labels = [
        (SWAP, "立即执行互换"),
        (SETTINGS, "打开设置"),
        (RELOAD, "重新加载配置"),
        (UPDATE, "检查更新"),
        (EXIT, "退出"),
    ];
    for (id, label) in labels {
        menu.append(&MenuItem::with_id(id.to_string(), label, true, None))?;
    }
    MenuEvent::set_event_handler(Some(|event: MenuEvent| {
        if let Ok(action) = event.id.0.parse::<usize>() {
            unsafe {
                let _ = PostMessageW(None, TRAY_EVENT, WPARAM(action), LPARAM(0));
            }
        }
    }));
    let _tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("WindowSwapper")
        .with_icon(icon()?)
        .build()
        .context("无法创建托盘图标")?;

    let path = config::path()?;
    let mut active = Config::defaults();
    let rules = active.validate()?;
    let displays = display::enumerate()?;
    active.screens.screen_a.clear();
    active.screens.screen_b.clear();
    if let [a, b] = displays.as_slice() {
        active.screens.screen_a = a.name.clone();
        active.screens.screen_b = b.name.clone();
    }
    let mut app = App {
        path,
        active,
        rules,
        key: None,
        settings: None,
    };
    let mut open_settings = false;
    match config::load(&app.path) {
        Ok(saved) => {
            if let Err(error) = app.apply(saved.clone(), false) {
                message(HWND::default(), &format!("{error:#}"), MB_OK | MB_ICONERROR);
                if saved.validate().is_ok() {
                    app.active = saved;
                    app.rules = app.active.validate()?;
                }
                open_settings = true;
            }
        }
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == ErrorKind::NotFound) =>
        {
            if displays.len() == 2 {
                if let Err(error) = app.apply(app.active.clone(), true) {
                    message(HWND::default(), &format!("{error:#}"), MB_OK | MB_ICONERROR);
                    open_settings = true;
                }
            } else {
                open_settings = true;
            }
        }
        Err(error) => {
            message(HWND::default(), &format!("{error:#}"), MB_OK | MB_ICONERROR);
            open_settings = true;
        }
    }
    if display::pair(&displays, &app.active.screens).is_err() {
        open_settings = true;
    }
    if app.key.is_none() {
        app.key = RegisteredKey::register(KEY_IDS[0], &app.active.hotkey).ok();
    }
    if open_settings {
        app.open_settings()?;
    }

    let mut updates = update::Checker::default();
    let _ = updates.start(false);
    let mut msg = MSG::default();
    loop {
        match unsafe { GetMessageW(&mut msg, None, 0, 0).0 } {
            -1 => return Err(windows::core::Error::from_win32().into()),
            0 => break,
            _ => {}
        }
        let result = match msg.message {
            TRAY_EVENT => match msg.wParam.0 {
                SWAP => app.swap(),
                SETTINGS => app.open_settings(),
                RELOAD => config::load(&app.path)
                    .and_then(|cfg| app.apply(cfg, false))
                    .map(|()| app.settings = None),
                UPDATE => {
                    if let Some(ready) = &updates.ready {
                        match offer_update(app.owner(), ready) {
                            Ok(true) => break,
                            Ok(false) => Ok(()),
                            Err(error) => Err(error),
                        }
                    } else if updates.in_progress() {
                        updates.manual = true;
                        message(
                            app.owner(),
                            "正在检查更新，请稍候。",
                            MB_OK | MB_ICONINFORMATION,
                        );
                        Ok(())
                    } else {
                        updates.start(true)
                    }
                }
                EXIT => break,
                _ => Ok(()),
            },
            WM_TIMER if updates.is_timer(msg.wParam.0) => match updates.poll() {
                Some(Ok(Some(ready))) => {
                    let ready = updates.ready.insert(ready);
                    match offer_update(app.owner(), ready) {
                        Ok(true) => break,
                        Ok(false) => Ok(()),
                        Err(error) => Err(error),
                    }
                }
                Some(Ok(None)) if std::mem::take(&mut updates.manual) => {
                    message(
                        app.owner(),
                        "已是最新正式版本。",
                        MB_OK | MB_ICONINFORMATION,
                    );
                    Ok(())
                }
                Some(Err(error)) if std::mem::take(&mut updates.manual) => Err(error),
                _ => Ok(()),
            },
            WM_HOTKEY
                if app
                    .key
                    .as_ref()
                    .is_some_and(|key| key.id as usize == msg.wParam.0) =>
            {
                if app.settings.as_ref().is_some_and(Settings::recording) {
                    Ok(())
                } else {
                    app.swap()
                }
            }
            settings::CLOSE if app.owner().0 as usize == msg.wParam.0 => {
                app.settings = None;
                Ok(())
            }
            settings::SAVE if app.owner().0 as usize == msg.wParam.0 => app
                .settings
                .as_ref()
                .context("设置窗口已关闭")
                .and_then(Settings::read)
                .and_then(|cfg| app.apply(cfg, true))
                .map(|()| app.settings = None),
            settings::PREVIEW if app.owner().0 as usize == msg.wParam.0 => app.preview(),
            settings::EDIT_RULE if app.owner().0 as usize == msg.wParam.0 => app
                .settings
                .as_mut()
                .context("设置窗口已关闭")
                .and_then(|settings| settings.edit_rule(msg.lParam.0 as i32)),
            _ => {
                if !app
                    .settings
                    .as_mut()
                    .is_some_and(|settings| settings.handle_message(&msg))
                {
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                Ok(())
            }
        };
        if let Err(error) = result {
            message(
                app.owner(),
                &format!("{error:#}"),
                MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
            );
        }
    }
    Ok(())
}

fn offer_update(owner: HWND, ready: &update::Prepared) -> Result<bool> {
    let prompt = format!(
        "WindowSwapper {} 已下载并校验。\n\n现在重启并安装更新吗？",
        ready.version
    );
    if message(
        owner,
        &prompt,
        MB_YESNO | MB_ICONINFORMATION | MB_DEFBUTTON2 | MB_SETFOREGROUND,
    ) != IDYES
    {
        return Ok(false);
    }
    ready.install_after_exit()?;
    Ok(true)
}

fn main() {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let result = match arguments.split_first() {
        Some((mode, args)) if mode == "--apply-update" => update::run_installer(args),
        Some((mode, args)) if mode == "--cleanup-update" => {
            update::cleanup_after_install(args);
            run()
        }
        _ => run(),
    };
    if let Err(error) = result {
        message(
            HWND::default(),
            &format!("{error:#}"),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicate_instance_until_handle_is_closed() -> Result<()> {
        let name = config::wide(&format!(r"Local\WindowSwapper.test.{}", std::process::id()));
        let name = PCWSTR(name.as_ptr());
        let first = claim_instance(name)?.context("first instance")?;
        assert!(claim_instance(name)?.is_none());
        drop(first);
        assert!(claim_instance(name)?.is_some());
        Ok(())
    }
}
