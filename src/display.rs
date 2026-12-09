use anyhow::{Result, bail};
use windows::Win32::{Foundation::*, Graphics::Gdi::*, UI::HiDpi::*};

#[derive(Clone)]
pub struct Display {
    pub handle: HMONITOR,
    pub name: String,
    pub bounds: RECT,
    pub work: RECT,
    pub dpi: u32,
    pub primary: bool,
}

pub fn enumerate() -> Result<Vec<Display>> {
    let mut displays = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(collect),
            LPARAM((&mut displays as *mut Vec<Display>) as isize),
        )
        .ok()?;
    }
    displays.sort_by(|a: &Display, b| b.primary.cmp(&a.primary).then_with(|| a.name.cmp(&b.name)));
    Ok(displays)
}

unsafe extern "system" fn collect(handle: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(handle, &mut info.monitorInfo) }.as_bool() {
        let name =
            String::from_utf16_lossy(info.szDevice.split(|&c| c == 0).next().unwrap_or_default());
        let (mut dpi, mut dpi_y) = (96, 96);
        if unsafe { GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) }.is_err() {
            dpi = 96;
        }
        unsafe { &mut *(data.0 as *mut Vec<Display>) }.push(Display {
            handle,
            name,
            bounds: info.monitorInfo.rcMonitor,
            work: info.monitorInfo.rcWork,
            dpi,
            primary: info.monitorInfo.dwFlags & 1 != 0,
        });
    }
    true.into()
}

pub fn pair<'a>(
    displays: &'a [Display],
    screens: &crate::config::Screens,
) -> Result<[&'a Display; 2]> {
    let find = |name: &str| displays.iter().find(|d| d.name.eq_ignore_ascii_case(name));
    match (find(&screens.screen_a), find(&screens.screen_b)) {
        (Some(a), Some(b)) if a.handle != b.handle => Ok([a, b]),
        _ => bail!("选定的屏幕不可用，请打开设置并选择两块不同的屏幕。"),
    }
}
