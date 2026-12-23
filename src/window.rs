use crate::{config::Rules, display::Display};
use anyhow::{Context, Result, bail, ensure};
use windows::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    UI::WindowsAndMessaging::*,
};

struct Candidate {
    hwnd: HWND,
    pid: u32,
    title: String,
    visible: RECT,
    outer: RECT,
    placement: WINDOWPLACEMENT,
    borderless_fullscreen: bool,
}

struct Snapshot<'a> {
    rules: &'a Rules,
    displays: [&'a Display; 2],
    groups: [Vec<Candidate>; 2],
}

pub struct Move<'a> {
    window: Candidate,
    source: &'a Display,
    target: &'a Display,
    rect: RECT,
    placement: Option<WINDOWPLACEMENT>,
    shrink: bool,
}

pub fn plan<'a>(rules: &Rules, displays: [&'a Display; 2], all: bool) -> Result<Vec<Move<'a>>> {
    let mut snapshot = Snapshot {
        rules,
        displays,
        groups: Default::default(),
    };
    unsafe {
        EnumWindows(
            Some(collect),
            LPARAM((&mut snapshot as *mut Snapshot<'_>) as isize),
        )?;
    }
    Ok(plan_groups(snapshot.groups, displays, all))
}

fn plan_groups<'a>(
    groups: [Vec<Candidate>; 2],
    displays: [&'a Display; 2],
    all: bool,
) -> Vec<Move<'a>> {
    groups
        .into_iter()
        .enumerate()
        .flat_map(|(i, group)| {
            group
                .into_iter()
                .take(if all { usize::MAX } else { 1 })
                .map(move |window| plan_move(window, displays[i], displays[1 - i]))
        })
        .collect()
}

unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
    let snapshot = unsafe { &mut *(data.0 as *mut Snapshot<'_>) };
    if let Some((index, candidate)) = candidate(hwnd, snapshot) {
        snapshot.groups[index].push(candidate);
    }
    true.into()
}

fn process_name(pid: u32) -> Option<String> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows::{Win32::System::Threading::*, core::PWSTR};
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let _owner = OwnedHandle::from_raw_handle(handle.0);
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
        let file = path[..len as usize].rsplit(|c| *c == b'\\' as u16).next()?;
        String::from_utf16(file).ok()
    }
}

#[test]
fn reads_current_executable_name() {
    assert_eq!(
        process_name(std::process::id()).as_deref(),
        std::env::current_exe()
            .unwrap()
            .file_name()
            .unwrap()
            .to_str()
    );
}

pub fn open_windows() -> Result<Vec<(String, String)>> {
    unsafe extern "system" fn collect_open(hwnd: HWND, data: LPARAM) -> BOOL {
        if let Some((pid, title)) = window_identity(hwnd)
            && let Some(name) = process_name(pid)
        {
            let entries = unsafe { &mut *(data.0 as *mut Vec<(String, String)>) };
            entries.push((name, title));
        }
        TRUE
    }
    let mut entries = Vec::<(String, String)>::new();
    unsafe {
        EnumWindows(
            Some(collect_open),
            LPARAM(std::ptr::from_mut(&mut entries) as isize),
        )?;
    }
    entries.sort();
    entries.dedup();
    Ok(entries)
}

fn window_identity(hwnd: HWND) -> Option<(u32, String)> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
        if ex.contains(WS_EX_TOOLWINDOW)
            || ex.contains(WS_EX_NOACTIVATE)
            || (!ex.contains(WS_EX_APPWINDOW)
                && GetWindow(hwnd, GW_OWNER).is_ok_and(|h| !h.is_invalid()))
        {
            return None;
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4).is_ok()
            && cloaked != 0
        {
            return None;
        }
        let mut buffer = vec![0u16; (GetWindowTextLengthW(hwnd).max(0) as usize).saturating_add(1)];
        let count = GetWindowTextW(hwnd, &mut buffer).max(0) as usize;
        let title = String::from_utf16_lossy(&buffer[..count]);
        (!title.trim().is_empty()).then_some((pid, title))
    }
}

fn candidate(hwnd: HWND, snapshot: &Snapshot<'_>) -> Option<(usize, Candidate)> {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            return None;
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
        let index = snapshot.displays.iter().position(|d| d.handle == monitor)?;
        let (pid, title) = window_identity(hwnd)?;
        if !snapshot.rules.matches_window(&title, || process_name(pid)) {
            return None;
        }
        let style = WINDOW_STYLE(GetWindowLongW(hwnd, GWL_STYLE) as u32);
        let (outer, visible) = bounds(hwnd).ok()?;
        let placement = placement(hwnd).ok()?;
        let borderless_fullscreen =
            is_borderless_fullscreen(style, &placement, visible, snapshot.displays[index].bounds);
        Some((
            index,
            Candidate {
                hwnd,
                pid,
                title,
                outer,
                visible,
                placement,
                borderless_fullscreen,
            },
        ))
    }
}

fn is_borderless_fullscreen(
    style: WINDOW_STYLE,
    placement: &WINDOWPLACEMENT,
    visible: RECT,
    monitor: RECT,
) -> bool {
    placement.showCmd != SW_SHOWMAXIMIZED.0 as u32
        && style.0 & (WS_CAPTION | WS_THICKFRAME).0 == 0
        && covers(visible, monitor, 2)
}

fn placement(hwnd: HWND) -> Result<WINDOWPLACEMENT> {
    let mut value = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe {
        GetWindowPlacement(hwnd, &mut value)?;
    }
    Ok(value)
}

fn bounds(hwnd: HWND) -> Result<(RECT, RECT)> {
    let mut outer = RECT::default();
    let mut visible = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut outer)?;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut visible as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
            || width(visible) <= 0
            || height(visible) <= 0
        {
            visible = outer;
        }
    }
    Ok((outer, visible))
}

fn width(r: RECT) -> i32 {
    r.right - r.left
}
fn height(r: RECT) -> i32 {
    r.bottom - r.top
}
fn covers(a: RECT, b: RECT, tolerance: i32) -> bool {
    a.left <= b.left + tolerance
        && a.top <= b.top + tolerance
        && a.right >= b.right - tolerance
        && a.bottom >= b.bottom - tolerance
}
fn near(a: RECT, b: RECT, tolerance: i32) -> bool {
    covers(a, b, tolerance) && covers(b, a, tolerance)
}

fn offset(r: RECT, x: i32, y: i32) -> RECT {
    RECT {
        left: r.left + x,
        top: r.top + y,
        right: r.right + x,
        bottom: r.bottom + y,
    }
}

fn workspace_offset(display: &Display) -> (i32, i32) {
    (
        display.work.left - display.bounds.left,
        display.work.top - display.bounds.top,
    )
}

fn scale(value: i32, from: u32, to: u32) -> i32 {
    (f64::from(value) * f64::from(to) / f64::from(from.max(1))).round() as i32
}

fn map_rect(rect: RECT, src: &Display, dst: &Display) -> (RECT, bool) {
    let desired_w = scale(width(rect), src.dpi, dst.dpi).max(1);
    let desired_h = scale(height(rect), src.dpi, dst.dpi).max(1);
    let w = desired_w.min(width(dst.work));
    let h = desired_h.min(height(dst.work));
    let ratio = |position, space| (f64::from(position) / f64::from(space).max(1.0)).clamp(0.0, 1.0);
    let x = dst.work.left
        + (ratio(rect.left - src.work.left, width(src.work) - width(rect))
            * f64::from(width(dst.work) - w))
        .round() as i32;
    let y = dst.work.top
        + (ratio(rect.top - src.work.top, height(src.work) - height(rect))
            * f64::from(height(dst.work) - h))
        .round() as i32;
    (
        RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        },
        w < desired_w || h < desired_h,
    )
}

fn zones(r: RECT) -> [RECT; 8] {
    let x = r.left + width(r) / 2;
    let y = r.top + height(r) / 2;
    let left = RECT { right: x, ..r };
    let right = RECT { left: x, ..r };
    [
        left,
        right,
        RECT { bottom: y, ..left },
        RECT { bottom: y, ..right },
        RECT { top: y, ..left },
        RECT { top: y, ..right },
        RECT { bottom: y, ..r },
        RECT { top: y, ..r },
    ]
}

fn plan_move<'a>(window: Candidate, src: &'a Display, dst: &'a Display) -> Move<'a> {
    if window.borderless_fullscreen {
        let w = width(window.visible).max(width(dst.bounds));
        let h = height(window.visible).max(height(dst.bounds));
        let left = dst.bounds.left - (w - width(dst.bounds)) / 2;
        let top = dst.bounds.top - (h - height(dst.bounds)) / 2;
        return Move {
            window,
            source: src,
            target: dst,
            rect: RECT {
                left,
                top,
                right: left + w,
                bottom: top + h,
            },
            placement: None,
            shrink: false,
        };
    }
    if window.placement.showCmd == SW_SHOWMAXIMIZED.0 as u32 {
        let (sx, sy) = workspace_offset(src);
        let (dx, dy) = workspace_offset(dst);
        let (rect, shrink) = map_rect(offset(window.placement.rcNormalPosition, sx, sy), src, dst);
        let placement = WINDOWPLACEMENT {
            rcNormalPosition: offset(rect, -dx, -dy),
            ptMaxPosition: POINT { x: -1, y: -1 },
            ..window.placement
        };
        return Move {
            window,
            source: src,
            target: dst,
            rect,
            placement: Some(placement),
            shrink,
        };
    }
    let zone = zones(src.work)
        .into_iter()
        .position(|r| near(r, window.visible, scale(12, 96, src.dpi)));
    let (rect, shrink) = zone.map_or_else(
        || map_rect(window.visible, src, dst),
        |i| (zones(dst.work)[i], false),
    );
    Move {
        window,
        source: src,
        target: dst,
        rect,
        placement: None,
        shrink,
    }
}

impl Move<'_> {
    pub fn preview_line(&self) -> String {
        let title = self.title().replace(['\r', '\n'], " ");
        let size = if self.window.borderless_fullscreen {
            "（无边框全屏）"
        } else if self.shrink {
            "（需确认缩小）"
        } else {
            ""
        };
        format!(
            "{} → {}\r\n    {}{}",
            self.source.name, self.target.name, title, size
        )
    }

    pub fn title(&self) -> &str {
        &self.window.title
    }

    pub fn warning(&self) -> Option<String> {
        self.shrink.then(|| {
            format!(
                "{} → {} × {} px{}",
                self.title(),
                width(self.rect),
                height(self.rect),
                if self.placement.is_some() {
                    "（还原尺寸）"
                } else {
                    ""
                }
            )
        })
    }

    pub fn apply(&self) -> Result<()> {
        let hwnd = self.window.hwnd;
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        ensure!(
            pid == self.window.pid
                && unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() },
            "窗口已关闭或不可移动"
        );
        ensure!(
            unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) } == self.source.handle
                && (unsafe { IsZoomed(hwnd) }.as_bool() == self.placement.is_some()),
            "窗口所在屏幕或最大化状态已改变"
        );
        if let Some(maximized) = self.placement {
            unsafe {
                SetWindowPlacement(hwnd, &maximized)?;
            }
            if unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) } != self.target.handle {
                let restored = WINDOWPLACEMENT {
                    showCmd: SW_SHOWNOACTIVATE.0 as u32,
                    ..maximized
                };
                unsafe {
                    SetWindowPlacement(hwnd, &restored)?;
                    SetWindowPlacement(hwnd, &maximized)?;
                }
            }
            let actual = placement(hwnd)?;
            ensure!(
                actual.showCmd == SW_SHOWMAXIMIZED.0 as u32,
                "窗口未保持最大化"
            );
            ensure!(
                near(actual.rcNormalPosition, maximized.rcNormalPosition, 2),
                "窗口未采用目标还原位置"
            );
        } else {
            self.position(self.window.outer, self.window.visible)?;
            let (outer, visible) = bounds(hwnd)?;
            if !near(visible, self.rect, 2) {
                self.position(outer, visible)?;
            }
            let (_, actual) = bounds(hwnd)?;
            ensure!(
                near(actual, self.rect, 2),
                "窗口实际尺寸或位置与目标不同（{} × {} px）",
                width(actual),
                height(actual)
            );
        }
        if unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) } != self.target.handle {
            bail!("窗口未到达目标屏幕");
        }
        Ok(())
    }

    fn position(&self, outer: RECT, visible: RECT) -> Result<()> {
        let target = RECT {
            left: self.rect.left + outer.left - visible.left,
            top: self.rect.top + outer.top - visible.top,
            right: self.rect.right + outer.right - visible.right,
            bottom: self.rect.bottom + outer.bottom - visible.bottom,
        };
        unsafe {
            SetWindowPos(
                self.window.hwnd,
                HWND::default(),
                target.left,
                target.top,
                width(target),
                height(target),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            )
        }
        .context("窗口拒绝更改位置")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an interactive Windows desktop with two monitors"]
    fn moves_test_window_between_real_monitors() -> Result<()> {
        use windows::{
            Win32::{System::LibraryLoader::GetModuleHandleW, UI::HiDpi::*},
            core::w,
        };

        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }

        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        }
        let displays = crate::display::enumerate()?;
        ensure!(displays.len() >= 2, "需要至少两块可用显示器");
        let (a, b) = (&displays[0], &displays[1]);
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!("WindowSwapper native test"),
                WS_OVERLAPPEDWINDOW,
                a.work.left + 60,
                a.work.top + 60,
                420,
                320,
                None,
                None,
                GetModuleHandleW(None)?,
                None,
            )?
        };
        let _guard = TestWindow(hwnd);
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        let snapshot = || -> Result<Candidate> {
            let (outer, visible) = bounds(hwnd)?;
            Ok(Candidate {
                hwnd,
                pid: std::process::id(),
                title: "Native test".into(),
                visible,
                outer,
                placement: placement(hwnd)?,
                borderless_fullscreen: false,
            })
        };
        plan_move(snapshot()?, a, b)
            .apply()
            .context("普通窗口 A → B")?;
        plan_move(snapshot()?, b, a)
            .apply()
            .context("普通窗口 B → A")?;

        let maximized = WINDOWPLACEMENT {
            showCmd: SW_SHOWMAXIMIZED.0 as u32,
            ..placement(hwnd)?
        };
        unsafe {
            SetWindowPlacement(hwnd, &maximized)?;
        }
        plan_move(snapshot()?, a, b)
            .apply()
            .context("最大化窗口 A → B")?;
        let restored = WINDOWPLACEMENT {
            showCmd: SW_SHOWNOACTIVATE.0 as u32,
            ..placement(hwnd)?
        };
        unsafe {
            SetWindowPlacement(hwnd, &restored)?;
        }
        ensure!(
            unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) } == b.handle,
            "还原后应位于屏幕 B"
        );
        let (outer, visible) = bounds(hwnd)?;
        let mut snapped = plan_move(snapshot()?, b, b);
        snapped.rect = zones(b.work)[2];
        snapped.position(outer, visible)?;
        plan_move(snapshot()?, b, a)
            .apply()
            .context("四分屏窗口 B → A")?;
        ensure!(
            near(bounds(hwnd)?.1, zones(a.work)[2], 2),
            "贴靠窗口应位于屏幕 A 左上区域"
        );
        let fullscreen = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!("WindowSwapper fullscreen test"),
                WS_POPUP,
                a.bounds.left,
                a.bounds.top,
                width(a.bounds),
                height(a.bounds),
                None,
                None,
                GetModuleHandleW(None)?,
                None,
            )?
        };
        let _fullscreen_guard = TestWindow(fullscreen);
        unsafe {
            let _ = ShowWindow(fullscreen, SW_SHOWNOACTIVATE);
        }
        let (outer, visible) = bounds(fullscreen)?;
        let placement = placement(fullscreen)?;
        let style = WINDOW_STYLE(unsafe { GetWindowLongW(fullscreen, GWL_STYLE) } as u32);
        let borderless_fullscreen = is_borderless_fullscreen(style, &placement, visible, a.bounds);
        ensure!(borderless_fullscreen, "应识别覆盖整个屏幕的无边框窗口");
        let window = Candidate {
            hwnd: fullscreen,
            pid: std::process::id(),
            title: "Fullscreen test".into(),
            outer,
            visible,
            placement,
            borderless_fullscreen,
        };
        plan_move(window, a, b)
            .apply()
            .context("无边框全屏窗口 A → B")?;
        let (_, moved) = bounds(fullscreen)?;
        ensure!(
            covers(moved, b.bounds, 2)
                && width(moved) >= width(visible)
                && height(moved) >= height(visible),
            "无边框全屏窗口应覆盖目标屏幕并保持原有宽高下限"
        );
        Ok(())
    }

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    fn screen(bounds: RECT, work: RECT, dpi: u32) -> Display {
        Display {
            handle: HMONITOR::default(),
            bounds,
            work,
            dpi,
            name: String::new(),
            primary: false,
        }
    }

    fn candidate_at(title: &str, visible: RECT) -> Candidate {
        Candidate {
            hwnd: HWND::default(),
            pid: 1,
            title: title.into(),
            visible,
            outer: visible,
            placement: WINDOWPLACEMENT::default(),
            borderless_fullscreen: false,
        }
    }

    #[test]
    fn borderless_fullscreen_covers_the_target_without_shrinking_either_dimension() {
        let a = screen(rect(-2560, 0, 0, 1440), rect(-2560, 0, 0, 1400), 144);
        let b = screen(rect(0, -400, 1920, 1520), rect(40, -400, 1920, 1520), 96);
        let mut window = candidate_at("Game", a.bounds);
        window.borderless_fullscreen =
            is_borderless_fullscreen(WS_POPUP, &window.placement, a.bounds, a.bounds);
        assert!(window.borderless_fullscreen);
        assert!(!is_borderless_fullscreen(
            WS_CAPTION,
            &window.placement,
            a.bounds,
            a.bounds
        ));
        assert!(!is_borderless_fullscreen(
            WS_POPUP,
            &window.placement,
            a.work,
            a.bounds
        ));
        let movement = plan_move(window, &a, &b);
        assert_eq!(width(movement.rect), 2560);
        assert_eq!(height(movement.rect), 1920);
        assert!(covers(movement.rect, b.bounds, 0));
        assert!(movement.warning().is_none());
        assert!(movement.preview_line().contains("Game（无边框全屏）"));
    }

    #[test]
    fn preserves_logical_size_and_bottom_right_alignment_in_both_directions() {
        let a = screen(rect(-1920, -200, 0, 880), rect(-1920, -160, 0, 880), 96);
        let b = screen(rect(0, 0, 2560, 1440), rect(48, 0, 2560, 1440), 144);
        let original = rect(-600, 480, 0, 880);
        let (moved, shrink) = map_rect(original, &a, &b);
        assert!(!shrink);
        assert!(near(moved, rect(1660, 840, 2560, 1440), 0));
        assert!(near(map_rect(moved, &b, &a).0, original, 0));
    }

    #[test]
    fn warns_only_for_a_dimension_that_requires_shrinking() {
        let a = screen(rect(0, 0, 2000, 1200), rect(0, 0, 2000, 1200), 96);
        let b = screen(rect(2000, 0, 3000, 1000), rect(2000, 0, 3000, 960), 144);
        let movement = plan_move(candidate_at("Wide", rect(100, 100, 900, 500)), &a, &b);
        assert_eq!(width(movement.rect), 1000);
        assert_eq!(height(movement.rect), 600);
        assert!(movement.warning().unwrap().contains("1000 × 600"));
        let movement = plan_move(candidate_at("Small", rect(100, 100, 600, 500)), &a, &b);
        assert!(movement.warning().is_none());
    }

    #[test]
    fn snap_zones_fill_the_corresponding_target_area() {
        let a = screen(rect(0, 0, 1920, 1080), rect(0, 0, 1920, 1040), 96);
        let b = screen(rect(-1280, 0, 0, 1024), rect(-1280, 32, 0, 1024), 144);
        for (source, target) in zones(a.work).into_iter().zip(zones(b.work)) {
            let movement = plan_move(candidate_at("Snapped", source), &a, &b);
            assert!(near(movement.rect, target, 0));
            assert!(movement.warning().is_none());
        }
    }

    #[test]
    fn maximized_restore_rect_uses_both_workspace_offsets() {
        let a = screen(rect(-1000, 0, 0, 800), rect(-1000, 40, 0, 800), 96);
        let b = screen(rect(0, 0, 1040, 760), rect(40, 0, 1040, 760), 96);
        let mut window = candidate_at("Maximized", a.work);
        window.placement.showCmd = SW_SHOWMAXIMIZED.0 as u32;
        window.placement.rcNormalPosition = rect(-900, 100, -500, 400);
        let movement = plan_move(window, &a, &b);
        assert!(near(movement.rect, rect(140, 100, 540, 400), 0));
        let placement = movement.placement.unwrap();
        assert_eq!(placement.showCmd, SW_SHOWMAXIMIZED.0 as u32);
        assert!(near(
            placement.rcNormalPosition,
            rect(100, 100, 500, 400),
            0
        ));
    }

    #[test]
    fn plans_single_sided_and_batch_moves_from_the_original_snapshot() {
        let a = screen(rect(0, 0, 1000, 800), rect(0, 0, 1000, 760), 96);
        let b = screen(rect(1000, 0, 2000, 800), rect(1000, 0, 2000, 760), 96);
        let left = || {
            vec![
                candidate_at("A front", rect(20, 20, 320, 300)),
                candidate_at("A back", rect(80, 80, 380, 360)),
            ]
        };
        let moves = plan_groups([left(), Vec::new()], [&a, &b], false);
        assert_eq!(moves.len(), 1);
        assert_eq!(moves[0].title(), "A front");
        assert!(std::ptr::eq(moves[0].target, &b));

        let moves = plan_groups(
            [
                left(),
                vec![candidate_at("B front", rect(1050, 50, 1350, 350))],
            ],
            [&a, &b],
            true,
        );
        assert_eq!(
            moves.iter().map(Move::title).collect::<Vec<_>>(),
            ["A front", "A back", "B front"]
        );
        assert!(std::ptr::eq(moves[1].target, &b));
        assert!(std::ptr::eq(moves[2].target, &a));
    }
}
