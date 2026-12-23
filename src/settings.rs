use crate::{
    config::{self, Config, Filter, Hotkey, Rule, RuleKind, Screens, wide},
    display::Display,
};
use anyhow::{Context, Result, bail};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{EM_SCROLLCARET, EM_SETSEL},
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

pub const SAVE: u32 = WM_APP + 1;
pub const CLOSE: u32 = WM_APP + 2;
pub const PREVIEW: u32 = WM_APP + 4;
pub const EDIT_RULE: u32 = WM_APP + 5;
const SCREEN_A: i32 = 101;
const SCREEN_B: i32 = 102;
const HOTKEY: i32 = 103;
const ALL: i32 = 106;
const PREVIEW_BUTTON: i32 = 108;
const PREVIEW_TEXT: i32 = 109;
const RULE_LIST: i32 = 110;
const RULE_KIND: i32 = 111;
const RULE_PATTERN: i32 = 112;
const RULE_ADD: i32 = 113;
const RULE_UPDATE: i32 = 114;
const RULE_DELETE: i32 = 115;
const RULE_UP: i32 = 116;
const RULE_DOWN: i32 = 117;
const PICK_WINDOW: i32 = 118;

struct Control {
    class: PCWSTR,
    label: &'static str,
    id: i32,
    style: u32,
    rect: [i32; 4],
}

const CONTROLS: &[Control] = &[
    Control {
        class: w!("STATIC"),
        label: "屏幕 A",
        id: 201,
        style: 0,
        rect: [16, 20, 100, 22],
    },
    Control {
        class: w!("COMBOBOX"),
        label: "",
        id: SCREEN_A,
        style: CBS_DROPDOWNLIST as u32 | WS_VSCROLL.0 | WS_TABSTOP.0,
        rect: [124, 16, 346, 250],
    },
    Control {
        class: w!("STATIC"),
        label: "屏幕 B",
        id: 202,
        style: 0,
        rect: [16, 56, 100, 22],
    },
    Control {
        class: w!("COMBOBOX"),
        label: "",
        id: SCREEN_B,
        style: CBS_DROPDOWNLIST as u32 | WS_VSCROLL.0 | WS_TABSTOP.0,
        rect: [124, 52, 346, 250],
    },
    Control {
        class: w!("STATIC"),
        label: "快捷键",
        id: 203,
        style: 0,
        rect: [16, 92, 100, 22],
    },
    Control {
        class: w!("EDIT"),
        label: "",
        id: HOTKEY,
        style: WS_BORDER.0 | WS_TABSTOP.0 | ES_READONLY as u32,
        rect: [124, 88, 346, 26],
    },
    Control {
        class: w!("STATIC"),
        label: "聚焦快捷键输入框后按下新组合。",
        id: 204,
        style: 0,
        rect: [124, 118, 346, 22],
    },
    Control {
        class: w!("STATIC"),
        label: "首条命中生效（标题填正则，进程填文件名，如 chrome.exe）",
        id: 205,
        style: 0,
        rect: [16, 152, 454, 22],
    },
    Control {
        class: w!("LISTBOX"),
        label: "",
        id: RULE_LIST,
        style: WS_BORDER.0
            | WS_TABSTOP.0
            | WS_VSCROLL.0
            | LBS_NOTIFY as u32
            | LBS_NOINTEGRALHEIGHT as u32,
        rect: [16, 178, 454, 104],
    },
    Control {
        class: w!("COMBOBOX"),
        label: "",
        id: RULE_KIND,
        style: CBS_DROPDOWNLIST as u32 | WS_TABSTOP.0,
        rect: [16, 291, 92, 110],
    },
    Control {
        class: w!("EDIT"),
        label: "",
        id: RULE_PATTERN,
        style: WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
        rect: [118, 291, 244, 26],
    },
    Control {
        class: w!("BUTTON"),
        label: "从窗口选择",
        id: PICK_WINDOW,
        style: WS_TABSTOP.0,
        rect: [370, 290, 100, 28],
    },
    Control {
        class: w!("BUTTON"),
        label: "添加",
        id: RULE_ADD,
        style: WS_TABSTOP.0,
        rect: [16, 328, 76, 28],
    },
    Control {
        class: w!("BUTTON"),
        label: "更新选中",
        id: RULE_UPDATE,
        style: WS_TABSTOP.0,
        rect: [101, 328, 87, 28],
    },
    Control {
        class: w!("BUTTON"),
        label: "删除",
        id: RULE_DELETE,
        style: WS_TABSTOP.0,
        rect: [197, 328, 76, 28],
    },
    Control {
        class: w!("BUTTON"),
        label: "上移",
        id: RULE_UP,
        style: WS_TABSTOP.0,
        rect: [282, 328, 80, 28],
    },
    Control {
        class: w!("BUTTON"),
        label: "下移",
        id: RULE_DOWN,
        style: WS_TABSTOP.0,
        rect: [371, 328, 99, 28],
    },
    Control {
        class: w!("BUTTON"),
        label: "交换所有匹配窗口",
        id: ALL,
        style: BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
        rect: [16, 370, 220, 24],
    },
    Control {
        class: w!("BUTTON"),
        label: "预览将移动的窗口",
        id: PREVIEW_BUTTON,
        style: WS_TABSTOP.0,
        rect: [16, 408, 180, 30],
    },
    Control {
        class: w!("BUTTON"),
        label: "保存",
        id: IDOK.0,
        style: BS_DEFPUSHBUTTON as u32 | WS_TABSTOP.0,
        rect: [280, 408, 88, 30],
    },
    Control {
        class: w!("BUTTON"),
        label: "取消",
        id: IDCANCEL.0,
        style: WS_TABSTOP.0,
        rect: [382, 408, 88, 30],
    },
];

pub struct Settings {
    pub hwnd: HWND,
    preview: HWND,
    hotkey: Hotkey,
    rules: Vec<Rule>,
    displays: Vec<Display>,
}

impl Settings {
    pub fn open(config: &Config, displays: Vec<Display>) -> Result<Self> {
        let instance = unsafe { GetModuleHandleW(None)? };
        let class = w!("WindowSwapperSettings");
        unsafe {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as usize as *mut _),
                lpszClassName: class,
                ..Default::default()
            });
        }
        let style = WS_CAPTION | WS_SYSMENU;
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_CONTROLPARENT,
                class,
                w!("WindowSwapper 设置"),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                510,
                360,
                None,
                None,
                instance,
                None,
            )?
        };
        let this = Self {
            hwnd,
            preview: HWND::default(),
            hotkey: config.hotkey.clone(),
            rules: config.filter.rules.clone(),
            displays,
        };
        for control in CONTROLS {
            let label = wide(control.label);
            unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    control.class,
                    PCWSTR(label.as_ptr()),
                    WS_CHILD | WS_VISIBLE | WINDOW_STYLE(control.style),
                    0,
                    0,
                    0,
                    0,
                    hwnd,
                    HMENU(control.id as usize as *mut _),
                    instance,
                    None,
                )?;
            }
        }
        layout(hwnd, unsafe { GetDpiForWindow(hwnd) });
        for (id, name) in [
            (SCREEN_A, &config.screens.screen_a),
            (SCREEN_B, &config.screens.screen_b),
        ] {
            for (index, display) in this.displays.iter().enumerate() {
                let label = wide(&format!(
                    "{}   {} × {}{}",
                    display.name,
                    display.bounds.right - display.bounds.left,
                    display.bounds.bottom - display.bounds.top,
                    if display.primary { "（主屏）" } else { "" }
                ));
                this.send(id, CB_ADDSTRING, 0, label.as_ptr() as isize);
                if display.name.eq_ignore_ascii_case(name) {
                    this.send(id, CB_SETCURSEL, index, 0);
                }
            }
        }
        this.set_text(HOTKEY, &this.hotkey.label())?;
        for kind in [
            RuleKind::Include,
            RuleKind::Exclude,
            RuleKind::ExcludeProcess,
        ] {
            let label = wide(kind.label());
            this.send(RULE_KIND, CB_ADDSTRING, 0, label.as_ptr() as isize);
        }
        this.refresh_rules(None)?;
        this.send(
            ALL,
            BM_SETCHECK,
            usize::from(config.screens.swap_all_matching),
            0,
        );
        this.focus();
        Ok(this)
    }

    pub fn focus(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    pub fn show_preview(&mut self, text: &str) -> Result<()> {
        let text = wide(text);
        unsafe {
            if self.preview.is_invalid() {
                let instance = GetModuleHandleW(None)?;
                let class = w!("WindowSwapperPreview");
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(preview_proc),
                    hInstance: instance.into(),
                    hCursor: LoadCursorW(None, IDC_ARROW)?,
                    hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as usize as *mut _),
                    lpszClassName: class,
                    ..Default::default()
                });
                let dpi = GetDpiForWindow(self.hwnd) as i32;
                let preview = CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    class,
                    w!("预览将移动的窗口"),
                    WS_CAPTION | WS_SYSMENU | WS_THICKFRAME,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    520 * dpi / 96,
                    360 * dpi / 96,
                    self.hwnd,
                    None,
                    instance,
                    None,
                )?;
                let edit = CreateWindowExW(
                    WS_EX_CLIENTEDGE,
                    w!("EDIT"),
                    PCWSTR::null(),
                    WS_CHILD
                        | WS_VISIBLE
                        | WS_VSCROLL
                        | WINDOW_STYLE((ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32),
                    0,
                    0,
                    0,
                    0,
                    preview,
                    HMENU(PREVIEW_TEXT as usize as *mut _),
                    instance,
                    None,
                );
                if let Err(error) = edit {
                    let _ = DestroyWindow(preview);
                    return Err(error.into());
                }
                self.preview = preview;
                SendMessageW(preview, WM_SIZE, WPARAM(0), LPARAM(0));
            }
            let edit = GetDlgItem(self.preview, PREVIEW_TEXT)?;
            let font = GetStockObject(DEFAULT_GUI_FONT);
            SendMessageW(edit, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            SetWindowTextW(edit, PCWSTR(text.as_ptr()))?;
            SendMessageW(edit, EM_SETSEL, WPARAM(0), LPARAM(0));
            SendMessageW(edit, EM_SCROLLCARET, WPARAM(0), LPARAM(0));
            let _ = ShowWindow(self.preview, SW_SHOW);
            let _ = SetForegroundWindow(self.preview);
            let _ = SetFocus(edit);
        }
        Ok(())
    }

    fn control(&self, id: i32) -> HWND {
        unsafe { GetDlgItem(self.hwnd, id).unwrap_or_default() }
    }

    fn send(&self, id: i32, msg: u32, w: usize, l: isize) -> isize {
        unsafe { SendMessageW(self.control(id), msg, WPARAM(w), LPARAM(l)).0 }
    }

    fn set_text(&self, id: i32, text: &str) -> Result<()> {
        let value = wide(text);
        unsafe {
            SetWindowTextW(self.control(id), PCWSTR(value.as_ptr()))?;
        }
        Ok(())
    }

    fn text(&self, id: i32) -> String {
        let control = self.control(id);
        unsafe {
            let mut value = vec![0; GetWindowTextLengthW(control).max(0) as usize + 1];
            let length = GetWindowTextW(control, &mut value).max(0) as usize;
            String::from_utf16_lossy(&value[..length])
        }
    }

    pub fn read(&self) -> Result<Config> {
        let screen = |id| {
            self.displays
                .get(self.send(id, CB_GETCURSEL, 0, 0) as usize)
                .map(|d| d.name.clone())
        };
        let (Some(screen_a), Some(screen_b)) = (screen(SCREEN_A), screen(SCREEN_B)) else {
            bail!("请选择屏幕 A 和屏幕 B。");
        };
        Ok(Config {
            hotkey: self.hotkey.clone(),
            screens: Screens {
                screen_a,
                screen_b,
                swap_all_matching: self.send(ALL, BM_GETCHECK, 0, 0) == 1,
            },
            filter: Filter {
                rules: self.rules.clone(),
            },
        })
    }

    fn selected_rule(&self) -> Option<usize> {
        let index = self.send(RULE_LIST, LB_GETCURSEL, 0, 0) as usize;
        self.rules.get(index).map(|_| index)
    }

    fn load_rule_editor(&self, index: Option<usize>) -> Result<()> {
        let rule = index.and_then(|index| self.rules.get(index));
        self.send(
            RULE_KIND,
            CB_SETCURSEL,
            rule.map_or(0, |r| r.kind as usize),
            0,
        );
        self.set_text(RULE_PATTERN, rule.map_or("", |rule| &rule.pattern))
    }

    fn refresh_rules(&self, selection: Option<usize>) -> Result<()> {
        self.send(RULE_LIST, LB_RESETCONTENT, 0, 0);
        for (index, rule) in self.rules.iter().enumerate() {
            let label = wide(&format!(
                "{}. [{}] {}",
                index + 1,
                rule.kind.label(),
                rule.pattern
            ));
            if self.send(RULE_LIST, LB_ADDSTRING, 0, label.as_ptr() as isize) < 0 {
                bail!("无法更新规则列表。");
            }
        }
        if let Some(index) = selection {
            self.send(RULE_LIST, LB_SETCURSEL, index, 0);
        }
        self.load_rule_editor(selection)
    }

    fn select_process(&self, name: &str) -> Result<()> {
        self.send(
            RULE_KIND,
            CB_SETCURSEL,
            RuleKind::ExcludeProcess as usize,
            0,
        );
        self.set_text(RULE_PATTERN, name)
    }

    fn pick_window(&self) -> Result<()> {
        let entries = crate::window::open_windows()?;
        if entries.is_empty() {
            bail!("当前没有可读取进程名的应用窗口。");
        }
        struct Menu(HMENU);
        impl Drop for Menu {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyMenu(self.0);
                }
            }
        }
        unsafe {
            let menu = Menu(CreatePopupMenu()?);
            for (index, (name, title)) in entries.iter().enumerate() {
                let label = wide(&window_label(name, title));
                AppendMenuW(menu.0, MF_STRING, index + 1, PCWSTR(label.as_ptr()))?;
            }
            let mut rect = RECT::default();
            GetWindowRect(self.control(PICK_WINDOW), &mut rect)?;
            let id = TrackPopupMenu(
                menu.0,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTALIGN,
                rect.right,
                rect.bottom,
                0,
                self.hwnd,
                None,
            )
            .0;
            if id > 0 {
                self.select_process(&entries[id as usize - 1].0)?;
            }
        }
        Ok(())
    }

    pub fn edit_rule(&mut self, command: i32) -> Result<()> {
        if command == PICK_WINDOW {
            return self.pick_window();
        }
        let selection = self.selected_rule();
        if command == RULE_LIST {
            return self.load_rule_editor(selection);
        }
        if matches!(command, RULE_ADD | RULE_UPDATE) {
            let kind = match self.send(RULE_KIND, CB_GETCURSEL, 0, 0) {
                0 => RuleKind::Include,
                1 => RuleKind::Exclude,
                2 => RuleKind::ExcludeProcess,
                _ => bail!("请选择规则类型"),
            };
            let rule = Rule {
                kind,
                pattern: self.text(RULE_PATTERN),
            };
            rule.compile().context("筛选规则无效")?;
            let index = if command == RULE_ADD {
                self.rules.push(rule);
                self.rules.len() - 1
            } else {
                let index = selection.context("请先选择要更新的规则。")?;
                self.rules[index] = rule;
                index
            };
            return self.refresh_rules(Some(index));
        }
        let index = selection.context("请先选择一条规则。")?;
        let next = match command {
            RULE_DELETE => {
                self.rules.remove(index);
                index.min(self.rules.len().saturating_sub(1))
            }
            RULE_UP if index > 0 => {
                self.rules.swap(index, index - 1);
                index - 1
            }
            RULE_DOWN if index + 1 < self.rules.len() => {
                self.rules.swap(index, index + 1);
                index + 1
            }
            _ => return Ok(()),
        };
        self.refresh_rules(self.rules.get(next).map(|_| next))
    }

    pub fn handle_message(&mut self, msg: &MSG) -> bool {
        if msg.hwnd == self.control(HOTKEY) && matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
            let modifiers = [
                (VK_MENU, "Alt"),
                (VK_CONTROL, "Ctrl"),
                (VK_SHIFT, "Shift"),
                (VK_LWIN, "Win"),
            ];
            let down = |key: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(key.0)) < 0 };
            let pressed: Vec<_> = modifiers
                .into_iter()
                .filter(|&(key, _)| down(key) || (key == VK_LWIN && down(VK_RWIN)))
                .map(|(_, name)| name.to_owned())
                .collect();
            if let Some(key) = config::key_name(msg.wParam.0 as u32).filter(|_| !pressed.is_empty())
            {
                self.hotkey = Hotkey {
                    modifiers: pressed,
                    key,
                };
                let _ = self.set_text(HOTKEY, &self.hotkey.label());
                return true;
            }
        }
        unsafe { IsDialogMessageW(self.hwnd, msg).as_bool() }
    }

    pub fn recording(&self) -> bool {
        unsafe { GetForegroundWindow() == self.hwnd && GetFocus() == self.control(HOTKEY) }
    }
}

impl Drop for Settings {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn window_label(name: &str, title: &str) -> String {
    let mut chars = title.chars();
    let mut short: String = chars.by_ref().take(64).collect();
    if chars.next().is_some() {
        short.push('…');
    }
    format!("{name}  —  {short}")
        .replace(['\r', '\n', '\t'], " ")
        .replace('&', "&&")
}

fn layout(hwnd: HWND, dpi: u32) {
    let scale = |n| n * dpi.max(96) as i32 / 96;
    unsafe {
        let font = CreateFontW(
            -scale(15),
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            0,
            w!("Microsoft YaHei UI"),
        );
        let old = SetWindowLongPtrW(hwnd, GWLP_USERDATA, font.0 as isize);
        for control in CONTROLS {
            if let Ok(child) = GetDlgItem(hwnd, control.id) {
                let [x, y, w, h] = control.rect.map(scale);
                let _ = SetWindowPos(child, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                SendMessageW(child, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            }
        }
        if old != 0 {
            let _ = DeleteObject(HGDIOBJ(old as *mut _));
        }
        let mut rect = RECT {
            right: scale(486),
            bottom: scale(454),
            ..Default::default()
        };
        if AdjustWindowRectExForDpi(
            &mut rect,
            WS_CAPTION | WS_SYSMENU,
            false,
            WS_EX_CONTROLPARENT,
            dpi,
        )
        .is_ok()
        {
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE,
            );
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CLOSE => {
                let _ = PostMessageW(None, CLOSE, WPARAM(hwnd.0 as usize), LPARAM(0));
            }
            WM_COMMAND if w.0 == PREVIEW_BUTTON as usize => {
                let _ = PostMessageW(None, PREVIEW, WPARAM(hwnd.0 as usize), LPARAM(0));
            }
            WM_COMMAND
                if matches!(
                    w.0 as i32,
                    RULE_ADD | RULE_UPDATE | RULE_DELETE | RULE_UP | RULE_DOWN | PICK_WINDOW
                ) || (w.0 & 0xffff == RULE_LIST as usize
                    && w.0 >> 16 == LBN_SELCHANGE as usize) =>
            {
                let _ = PostMessageW(
                    None,
                    EDIT_RULE,
                    WPARAM(hwnd.0 as usize),
                    LPARAM((w.0 & 0xffff) as isize),
                );
            }
            WM_COMMAND if w.0 == IDOK.0 as usize || w.0 == IDCANCEL.0 as usize => {
                let _ = PostMessageW(
                    None,
                    if w.0 == IDOK.0 as usize { SAVE } else { CLOSE },
                    WPARAM(hwnd.0 as usize),
                    LPARAM(0),
                );
            }
            WM_DPICHANGED => {
                let rect = &*(l.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                layout(hwnd, (w.0 & 0xffff) as u32);
            }
            WM_NCDESTROY => {
                let font = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
                if font != 0 {
                    let _ = DeleteObject(HGDIOBJ(font as *mut _));
                }
                return DefWindowProcW(hwnd, msg, w, l);
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
    }
    LRESULT(0)
}

unsafe extern "system" fn preview_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            WM_SIZE => {
                let mut rect = RECT::default();
                if let Ok(edit) = GetDlgItem(hwnd, PREVIEW_TEXT)
                    && GetClientRect(hwnd, &mut rect).is_ok()
                {
                    let _ = MoveWindow(edit, 0, 0, rect.right, rect.bottom, true);
                }
            }
            WM_DPICHANGED => {
                let rect = &*(l.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_labels_escape_mnemonics_and_bound_titles() {
        assert_eq!(window_label("A&B.exe", "标题\t&"), "A&&B.exe  —  标题 &&");
        assert!(window_label("a.exe", &"窗".repeat(65)).ends_with('…'));
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn preview_updates_an_owned_window() -> Result<()> {
        let mut settings = Settings::open(&Config::defaults(), Vec::new())?;
        settings.select_process("a.exe")?;
        settings.edit_rule(RULE_ADD)?;
        assert_eq!(settings.rules[1].kind, RuleKind::ExcludeProcess);
        assert_eq!(settings.rules[1].pattern, "a.exe");
        settings.edit_rule(RULE_DELETE)?;
        settings.send(RULE_KIND, CB_SETCURSEL, 0, 0);
        settings.set_text(RULE_PATTERN, "Editor")?;
        settings.edit_rule(RULE_ADD)?;
        assert_eq!(settings.rules[1].kind, RuleKind::Include);
        settings.edit_rule(RULE_UP)?;
        assert_eq!(settings.rules[0].pattern, "Editor");
        settings.set_text(RULE_PATTERN, "[")?;
        assert!(settings.edit_rule(RULE_UPDATE).is_err());
        assert_eq!(settings.rules[0].pattern, "Editor");
        settings.set_text(RULE_PATTERN, "Browser")?;
        settings.edit_rule(RULE_UPDATE)?;
        assert_eq!(settings.rules[0].pattern, "Browser");
        settings.edit_rule(RULE_DELETE)?;
        assert_eq!(settings.rules.len(), 1);
        settings.show_preview("A → B\r\n    Editor")?;
        let preview = settings.preview;
        settings.show_preview("当前没有会被移动的窗口。")?;
        assert_eq!(settings.preview, preview);
        let edit = unsafe { GetDlgItem(preview, PREVIEW_TEXT)? };
        let mut text = [0; 128];
        let len = unsafe { GetWindowTextW(edit, &mut text) };
        assert_eq!(
            String::from_utf16_lossy(&text[..len as usize]),
            "当前没有会被移动的窗口。"
        );
        drop(settings);
        assert!(!unsafe { IsWindow(preview) }.as_bool());
        Ok(())
    }
}
